//! Opted-in personal metadata only. One exact root, one directory level, no links or bodies.
use crate::discovery::{bounded_names, child, directory, frontmatter, metadata, stamp_file};
use crate::*;
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub struct PersonalScan {
    pub rows: Vec<CapabilityDescriptorV1>,
    pub stamp: String,
    pub skipped: usize,
}

/// Additional frontmatter is opaque metadata: discard every non-name/description
/// top-level field and its indented continuation. Never interpret tags, aliases,
/// tool permissions, paths, commands, YAML anchors or execution instructions.
fn personal_metadata(bytes: &[u8]) -> Result<(String, String)> {
    let text = std::str::from_utf8(bytes).map_err(|_| RegistryError::Invalid)?;
    let mut selected = String::from("---\n");
    let mut keys = std::collections::HashSet::new();
    let mut keep = false;
    for line in text.lines().skip(1) {
        if line == "---" {
            break;
        }
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with(' ') {
            if keep {
                selected.push_str(line);
                selected.push('\n');
            }
            continue;
        }
        if line.contains('\t') {
            return Err(RegistryError::UnsupportedMetadata);
        }
        let (key, _) = line
            .split_once(':')
            .ok_or(RegistryError::UnsupportedMetadata)?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(RegistryError::UnsupportedMetadata);
        }
        if !keys.insert(key) {
            return Err(RegistryError::Duplicate);
        }
        keep = matches!(key, "name" | "description");
        if keep {
            selected.push_str(line);
            selected.push('\n');
        }
    }
    selected.push_str("---\n");
    metadata(selected.as_bytes())
}

/// `home` comes only from the native host, never the renderer or a project picker.
/// No symlink (including the root), hardlink, hidden entry or recursion is admitted.
/// Bad individual entries are counted and skipped; global budget/cancel fails closed.
pub fn discover_personal(
    home: &Path,
    scope: &CapabilityScope,
    current: &dyn Fn() -> bool,
) -> Result<PersonalScan> {
    validate_scope(scope)?;
    let until = Instant::now() + Duration::from_secs(2);
    let current = || current() && Instant::now() <= until;
    if !current() {
        return Err(RegistryError::Cancelled);
    }
    let home = directory(home)?;
    let agents = child(&home, ".agents", true)?;
    let root = child(&agents, "skills", true)?;
    let before = stamp_file(&root)?;
    let mut stamps = before.clone();
    let mut rows = Vec::new();
    let mut skipped = 0;
    // 512 entries x 16 KiB read maximum = at most 8 MiB total metadata bytes,
    // including failed entries, with a shared two-second deadline.
    for name in bounded_names(&root, MAX_PERSONAL_ENTRIES, false)? {
        if !current() {
            return Err(RegistryError::Cancelled);
        }
        let entry = (|| -> Result<CapabilityDescriptorV1> {
            let dir = child(&root, &name, true)?;
            let mut file = child(&dir, "SKILL.md", false)?;
            let prior = stamp_file(&file)?;
            let bytes = frontmatter(&mut file, &current, until)?;
            if stamp_file(&file)? != prior {
                return Err(RegistryError::SourceChanged);
            }
            stamps.push_str(&name);
            stamps.push_str(&prior);
            stamps.push_str(&digest(&bytes));
            let (skill, description) = personal_metadata(&bytes)?;
            if skill != name {
                return Err(RegistryError::Invalid);
            }
            let mut row = manual_descriptor(scope, ManualCapability {
                kind: CapabilityKind::Skill, name: skill, description, arguments: vec![],
                grammar: GrammarMetadata { kind: GrammarKind::Unknown, reported_token: None, documentation: None },
                risk_note: "Personal name and description only. Instructions, assets and scripts were not read. Preparation does not authorize Run.".into(),
                permission_notes: vec![],
            })?;
            row.provenance = CapabilityProvenance {
                method: SourceMethod::PersonalSkillMetadata,
                source_key: format!("personal/{name}/SKILL.md"),
                metadata_sha256: digest(&bytes),
                source_version: "personal-frontmatter-v1".into(),
            };
            Ok(row)
        })();
        match entry {
            Ok(row) => rows.push(row),
            Err(
                error @ (RegistryError::Cancelled
                | RegistryError::Expired
                | RegistryError::SourceChanged),
            ) => return Err(error),
            Err(_) => {
                skipped += 1;
                stamps.push_str(&format!("skipped:{name}"));
            }
        }
    }
    if !current() {
        return Err(RegistryError::Cancelled);
    }
    if stamp_file(&root)? != before {
        return Err(RegistryError::SourceChanged);
    }
    Ok(PersonalScan {
        rows,
        stamp: digest(stamps.as_bytes()),
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatible_fields_are_discarded_not_promoted() {
        let value = personal_metadata(b"---\nname: sketch-loop\ndescription: Make a prompt.\nlicense: MIT\nmetadata:\n  vendor:\n    tags: [secret, tools]\n    name: injected\nallowed-tools: [shell]\n---\n").unwrap();
        assert_eq!(value, ("sketch-loop".into(), "Make a prompt.".into()));
        assert!(
            personal_metadata(b"---\nname: safe\nname: duplicate\ndescription: hi\n---\n").is_err()
        );
        assert!(personal_metadata(b"---\nname: safe\ndescription: *alias\n---\n").is_err());
    }
}
