//! Read-only exact project metadata. No skill bodies, scripts, external roots or destination process.
use crate::*;
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString},
    fs::File,
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
pub(crate) fn child(parent: &File, name: &str, directory: bool) -> Result<File> {
    let name = CString::new(name).map_err(|_| RegistryError::UnsafeSource)?;
    let flags = libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | if directory { libc::O_DIRECTORY } else { 0 };
    // SAFETY: `parent` keeps its descriptor open for the call and `name` is NUL-terminated;
    // `O_NOFOLLOW` keeps the open on this exact entry.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(RegistryError::Unavailable);
    }
    // SAFETY: `fd` is a fresh descriptor that nothing else owns; `File` closes it on drop.
    let file = unsafe { File::from_raw_fd(fd) };
    let m = file.metadata().map_err(|_| RegistryError::Unavailable)?;
    if (directory && !m.is_dir()) || (!directory && (!m.is_file() || m.nlink() != 1)) {
        return Err(RegistryError::UnsafeSource);
    }
    Ok(file)
}
/// Walk every component without following symlinks, including a root swapped after a picker.
pub(crate) fn directory(path: &Path) -> Result<File> {
    use std::path::Component;
    if !path.is_absolute() {
        return Err(RegistryError::UnsafeSource);
    }
    let mut dir = File::open("/").map_err(|_| RegistryError::Unavailable)?;
    for part in path.components() {
        match part {
            Component::RootDir => {}
            Component::Normal(s) => {
                dir = child(&dir, s.to_str().ok_or(RegistryError::UnsafeSource)?, true)?;
            }
            _ => return Err(RegistryError::UnsafeSource),
        }
    }
    Ok(dir)
}
pub fn picked_project(path: &Path) -> Result<PathBuf> {
    let canonical = std::fs::canonicalize(path).map_err(|_| RegistryError::Unavailable)?;
    // Native picker may return /tmp rather than /private/tmp; store only canonical exact grant.
    let _ = directory(&canonical)?;
    Ok(canonical)
}
pub(crate) fn names(dir: &File) -> Result<Vec<String>> {
    bounded_names(dir, MAX_ENTRIES, true)
}
pub(crate) fn bounded_names(dir: &File, limit: usize, strict: bool) -> Result<Vec<String>> {
    let mut stream = DirStream::open(dir)?;
    let mut names = Vec::new();
    let mut examined = 0;
    while let Some(name) = stream.next_name() {
        examined += 1;
        if examined > limit + 2 {
            return Err(RegistryError::TooLarge);
        }
        let Ok(name) = name else {
            if !strict {
                continue;
            }
            return Err(RegistryError::UnsafeSource);
        };
        if name.starts_with('.') {
            continue;
        }
        if strict
            && !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(RegistryError::UnsafeSource);
        }
        names.push(name);
        if names.len() > limit {
            return Err(RegistryError::TooLarge);
        }
    }
    names.sort();
    Ok(names)
}
/// A directory stream over a duplicate of an already-opened descriptor, so listing never
/// re-resolves a path. Closed exactly once, on drop.
struct DirStream(std::ptr::NonNull<libc::DIR>);
impl DirStream {
    fn open(dir: &File) -> Result<Self> {
        // SAFETY: `dup` reads only the descriptor number; `dir` keeps its own descriptor open
        // for the duration of the call.
        let fd = unsafe { libc::dup(dir.as_raw_fd()) };
        if fd < 0 {
            return Err(RegistryError::Unavailable);
        }
        // SAFETY: `fd` is a fresh descriptor owned here. On success the stream owns it and
        // `closedir` closes it; on failure it is still ours.
        let stream = unsafe { libc::fdopendir(fd) };
        match std::ptr::NonNull::new(stream) {
            Some(stream) => Ok(Self(stream)),
            None => {
                // SAFETY: `fdopendir` failed, so `fd` is still owned here and closed once.
                unsafe { libc::close(fd) };
                Err(RegistryError::Unavailable)
            }
        }
    }
    /// The next entry's name, `Err` when it is not UTF-8; `None` at the end of the stream.
    fn next_name(&mut self) -> Option<std::result::Result<String, std::str::Utf8Error>> {
        // SAFETY: the stream is open until drop, and `&mut self` makes this the only reader.
        let entry = unsafe { libc::readdir(self.0.as_ptr()) };
        if entry.is_null() {
            return None;
        }
        // SAFETY: a non-null entry, and its NUL-terminated `d_name`, stay valid until the next
        // `readdir` or `closedir` on this stream; the name is copied out before either.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        Some(name.to_str().map(str::to_owned))
    }
}
impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: the stream came from `fdopendir` and is closed only here.
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}
fn skills_root(project: &Path) -> Result<File> {
    let project = directory(project)?;
    let agents = child(&project, ".agents", true)?;
    child(&agents, "skills", true)
}
pub(crate) fn stamp_file(f: &File) -> Result<String> {
    let m = f.metadata().map_err(|_| RegistryError::Unavailable)?;
    Ok(format!(
        "{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime_nsec()
    ))
}
pub fn metadata_stamp(project: &Path, current: &dyn Fn() -> bool) -> Result<String> {
    let root = skills_root(project)?;
    let mut s = stamp_file(&root)?;
    for name in names(&root)? {
        if !current() {
            return Err(RegistryError::Cancelled);
        }
        let dir = child(&root, &name, true)?;
        let file = child(&dir, "SKILL.md", false)?;
        s.push_str(&name);
        s.push_str(&stamp_file(&file)?);
    }
    Ok(digest(s.as_bytes()))
}
pub(crate) fn frontmatter(
    file: &mut File,
    current: &dyn Fn() -> bool,
    until: Instant,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut line = Vec::new();
    let mut first = true;
    loop {
        if !current() {
            return Err(RegistryError::Cancelled);
        }
        if Instant::now() > until {
            return Err(RegistryError::Expired);
        }
        // Check before reading: never consume a byte beyond the metadata budget.
        if bytes.len() >= MAX_METADATA_BYTES {
            return Err(RegistryError::TooLarge);
        }
        let mut byte = [0];
        if file
            .read(&mut byte)
            .map_err(|_| RegistryError::Unavailable)?
            == 0
        {
            return Err(RegistryError::UnsupportedMetadata);
        }
        bytes.push(byte[0]);
        line.push(byte[0]);
        if byte[0] == b'\n' {
            let stripped = line.strip_suffix(b"\n").unwrap_or(&line);
            let stripped = stripped.strip_suffix(b"\r").unwrap_or(stripped);
            if first {
                if stripped != b"---" {
                    return Err(RegistryError::UnsupportedMetadata);
                }
                first = false;
            } else if stripped == b"---" {
                return Ok(bytes);
            }
            line.clear();
        }
    }
}
fn scalar(value: &str) -> Result<String> {
    if value.starts_with('"') {
        return serde_json::from_str::<String>(value)
            .map_err(|_| RegistryError::UnsupportedMetadata);
    }
    if value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2 {
        return Ok(value[1..value.len() - 1].replace("''", "'"));
    }
    if value.is_empty()
        || value
            .chars()
            .any(|c| matches!(c, '[' | ']' | '{' | '}' | '&' | '*' | '!' | '\t'))
        || value.contains(": ")
        || value.contains(" #")
    {
        return Err(RegistryError::UnsupportedMetadata);
    }
    Ok(value.into())
}
/// Explicitly bounded YAML scalar subset; unsupported YAML is rejected, never guessed.
pub(crate) fn metadata(bytes: &[u8]) -> Result<(String, String)> {
    let text = std::str::from_utf8(bytes).map_err(|_| RegistryError::Invalid)?;
    let lines: Vec<_> = text.lines().collect();
    let mut fields = BTreeMap::new();
    let mut i = 1;
    while i + 1 < lines.len() {
        let line = lines[i];
        i += 1;
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once(':')
            .ok_or(RegistryError::UnsupportedMetadata)?;
        if !matches!(key, "name" | "description") {
            return Err(RegistryError::UnsupportedMetadata);
        }
        let value = value.trim();
        let value = if matches!(value, "|" | ">" | "|-" | ">-") {
            let mut body = Vec::new();
            while i + 1 < lines.len() && (lines[i].starts_with("  ") || lines[i].is_empty()) {
                body.push(lines[i].strip_prefix("  ").unwrap_or(""));
                i += 1;
            }
            if body.is_empty() {
                return Err(RegistryError::UnsupportedMetadata);
            }
            body.join(if value.starts_with('>') { " " } else { "\n" })
        } else {
            scalar(value)?
        };
        if fields.insert(key, value).is_some() {
            return Err(RegistryError::Duplicate);
        }
    }
    let name = fields.remove("name").ok_or(RegistryError::Invalid)?;
    let desc = fields.remove("description").ok_or(RegistryError::Invalid)?;
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || name.starts_with('-')
        || name.ends_with('-')
        || name.contains("--")
    {
        return Err(RegistryError::Invalid);
    }
    Ok((name, desc))
}
pub fn discover_project(
    destination: &DestinationRecord,
    current: &dyn Fn() -> bool,
) -> Result<(Vec<CapabilityDescriptorV1>, String)> {
    if destination.scope.adapter != DestinationAdapter::CodexProjectSkills
        || !destination.discovery_enabled
    {
        return Err(RegistryError::Unavailable);
    }
    let until = Instant::now() + Duration::from_secs(2);
    let path = Path::new(&destination.project_root);
    let before = metadata_stamp(path, current)?;
    let root = skills_root(path)?;
    let mut descriptors = Vec::new();
    for name in names(&root)? {
        let dir = child(&root, &name, true)?;
        let mut file = child(&dir, "SKILL.md", false)?;
        let prior = stamp_file(&file)?;
        let bytes = frontmatter(&mut file, current, until)?;
        if stamp_file(&file)? != prior {
            return Err(RegistryError::SourceChanged);
        }
        let (skill, description) = metadata(&bytes)?;
        if skill != name {
            return Err(RegistryError::Invalid);
        }
        let mut d = manual_descriptor(
            &destination.scope,
            ManualCapability {
                kind: CapabilityKind::Skill,
                name: skill,
                description,
                arguments: vec![],
                grammar: GrammarMetadata {
                    kind: GrammarKind::Unknown,
                    reported_token: None,
                    documentation: Some("https://developers.openai.com/codex/skills/".into()),
                },
                risk_note: "Skill instructions and dependencies were not read or executed.".into(),
                permission_notes: vec![],
            },
        )?;
        d.provenance = CapabilityProvenance {
            method: SourceMethod::ProjectSkillMetadata,
            source_key: format!("{name}/SKILL.md"),
            metadata_sha256: digest(&bytes),
            source_version: "codex-frontmatter-subset-v1".into(),
        };
        descriptors.push(d);
    }
    if !current() {
        return Err(RegistryError::Cancelled);
    }
    if Instant::now() > until {
        return Err(RegistryError::Expired);
    }
    let after = metadata_stamp(path, current)?;
    if before != after {
        return Err(RegistryError::SourceChanged);
    }
    Ok((descriptors, after))
}

/// Explicit full-file review, separate from metadata-only discovery. Reads one verified
/// descriptor-relative file through no-follow directory handles; never trusts source_key.
pub fn read_skill_for_review(
    project: &Path,
    descriptor: &CapabilityDescriptorV1,
) -> Result<String> {
    use std::io::{Seek, SeekFrom};
    let name = &descriptor.name;
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || descriptor.provenance.source_key != format!("{name}/SKILL.md")
        || descriptor.provenance.method != SourceMethod::ProjectSkillMetadata
    {
        return Err(RegistryError::UnsafeSource);
    }
    let root = skills_root(project)?;
    let dir = child(&root, name, true)?;
    let mut file = child(&dir, "SKILL.md", false)?;
    let before = stamp_file(&file)?;
    let header = frontmatter(&mut file, &|| true, Instant::now() + Duration::from_secs(2))?;
    let (actual_name, description) = metadata(&header)?;
    if actual_name != *name
        || description != descriptor.description
        || digest(&header) != descriptor.provenance.metadata_sha256
    {
        return Err(RegistryError::SourceChanged);
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| RegistryError::Unavailable)?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| RegistryError::Unavailable)?;
    if bytes.len() > 65536 {
        return Err(RegistryError::TooLarge);
    }
    if stamp_file(&file)? != before {
        return Err(RegistryError::SourceChanged);
    }
    String::from_utf8(bytes).map_err(|_| RegistryError::Invalid)
}
