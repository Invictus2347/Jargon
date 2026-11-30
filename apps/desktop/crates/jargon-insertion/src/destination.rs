//! The control that will receive a Command result: its role and the text on each side of the
//! cursor, read natively from the focused element. Pure and deterministic like the thread
//! extractor, so every app shape is covered by synthetic dumps instead of a live app.
//!
//! The native walker (`window_context.rs`'s Objective-C side) emits one `focus` record next to
//! the window tree. Secure fields are never read: a password field makes the whole window
//! ineligible before this record is written, and protected content is skipped natively.
use crate::thread_extract::{AxDump, ThreadFacts};

/// Most field text kept before and after the cursor (bytes, after UTF-8 encoding).
pub const MAX_BEFORE: usize = 4096;
pub const MAX_AFTER: usize = 1024;
const MAX_LABEL: usize = 200;

/// Native reading of the focused element. Text is already bounded by the native side to the
/// stretch around the cursor; Rust bounds it again because the wire is untrusted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusRecord {
    pub role: String,
    pub subrole: String,
    /// AXDescription, else AXPlaceholderValue, else AXTitle: the field's accessible name.
    pub label: String,
    /// Characters in the whole field, when the app reports it.
    pub total_chars: Option<u32>,
    /// UTF-16 offset of the cursor, when the app reports a selection range.
    pub caret: Option<u32>,
    /// False when the element is not a text control or its text was not readable.
    pub readable: bool,
    pub before_clipped: bool,
    pub after_clipped: bool,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    SearchBox,
    SingleLine,
    MultiLine,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Mail,
    Chat,
    Document,
    Code,
    Search,
    Other,
}
/// Everything the model is told about where its text will land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestinationFacts {
    pub kind: FieldKind,
    pub surface: Surface,
    pub app: Option<String>,
    pub label: Option<String>,
    pub readable: bool,
    pub caret_known: bool,
    pub before: String,
    pub after: String,
    pub before_clipped: bool,
    pub after_clipped: bool,
}
impl Drop for DestinationFacts {
    /// Field text is memory-only and never outlives its capture lease.
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.before.zeroize();
        self.after.zeroize();
        self.label.zeroize();
    }
}

// ---------------------------------------------------------------- bounding

fn strip_controls(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
/// Keeps the END of `text` (the stretch nearest the cursor), at most `max` bytes.
fn keep_tail(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    (text[start..].to_owned(), true)
}
/// Keeps the START of `text`, at most `max` bytes.
fn keep_head(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}
fn label_of(text: &str) -> Option<String> {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = strip_controls(&t);
    (!t.is_empty()).then(|| keep_head(&t, MAX_LABEL).0)
}

impl FocusRecord {
    /// Clamps every field of a record parsed from the wire to the bounds the model may receive.
    pub fn bounded(mut self) -> Self {
        let (before, cut_before) = keep_tail(&strip_controls(&self.before), MAX_BEFORE);
        let (after, cut_after) = keep_head(&strip_controls(&self.after), MAX_AFTER);
        self.before = before;
        self.after = after;
        self.before_clipped |= cut_before;
        self.after_clipped |= cut_after;
        self.label = label_of(&self.label).unwrap_or_default();
        self.role = keep_head(&self.role, 64).0;
        self.subrole = keep_head(&self.subrole, 64).0;
        // The native side never reads a secure field; refuse again if a record claims one.
        if self.subrole == "AXSecureTextField"
            || self.label.to_ascii_lowercase().contains("password")
        {
            self.readable = false;
        }
        if !self.readable {
            self.before.clear();
            self.after.clear();
            self.before_clipped = false;
            self.after_clipped = false;
        }
        self
    }
}

// ---------------------------------------------------------------- classification

fn mentions_search(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("search") || t.contains("query")
}
fn text_role(role: &str) -> bool {
    matches!(role, "AXTextField" | "AXTextArea" | "AXComboBox")
}
/// Field role from the accessibility role, subrole and name, never from the app's brand.
pub fn classify_kind(rec: &FocusRecord) -> FieldKind {
    if rec.subrole == "AXSearchField" {
        return FieldKind::SearchBox;
    }
    if !text_role(&rec.role) {
        return FieldKind::Unknown;
    }
    // A composer named "Message to #search-ideas" is not a search box: only a text field may
    // mention search anywhere in its name, an editor must start with it.
    let named_search = if rec.role == "AXTextArea" {
        rec.label.to_ascii_lowercase().starts_with("search")
    } else {
        mentions_search(&rec.label)
    };
    if named_search {
        return FieldKind::SearchBox;
    }
    if rec.role == "AXTextArea" || rec.before.contains('\n') || rec.after.contains('\n') {
        return FieldKind::MultiLine;
    }
    FieldKind::SingleLine
}
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}
fn host_is(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}
fn surface_of_app(bundle: &str) -> Option<Surface> {
    const MAIL: &[&str] = &[
        "com.apple.mail",
        "com.microsoft.outlook",
        "com.readdle.",
        "it.bloop.airmail",
        "com.superhuman.",
    ];
    const CHAT: &[&str] = &[
        "com.tinyspeck.slackmacgap",
        "com.hnc.discord",
        "com.apple.mobilesms",
        "com.microsoft.teams",
        "ru.keepcoder.telegram",
        "net.whatsapp.whatsapp",
    ];
    const DOCUMENT: &[&str] = &[
        "com.microsoft.word",
        "com.apple.iwork.pages",
        "com.apple.textedit",
        "com.apple.notes",
        "md.obsidian",
        "notion.id",
        "com.google.drivefs",
    ];
    const CODE: &[&str] = &[
        "com.apple.dt.xcode",
        "com.microsoft.vscode",
        "com.todesktop.",
        "com.sublimetext.",
        "com.jetbrains.",
        "dev.zed.",
        "com.panic.nova",
    ];
    let b = bundle.to_ascii_lowercase();
    let hit = |list: &[&str]| list.iter().any(|p| b.starts_with(p));
    if hit(MAIL) {
        Some(Surface::Mail)
    } else if hit(CHAT) {
        Some(Surface::Chat)
    } else if hit(DOCUMENT) {
        Some(Surface::Document)
    } else if hit(CODE) {
        Some(Surface::Code)
    } else {
        None
    }
}
fn surface_of_url(url: &str) -> Option<Surface> {
    let host = host_of(url)?;
    let any = |domains: &[&str]| domains.iter().any(|d| host_is(&host, d));
    if any(&[
        "mail.google.com",
        "mail.yahoo.com",
        "outlook.live.com",
        "outlook.office.com",
        "outlook.office365.com",
        "mail.proton.me",
        "fastmail.com",
    ]) {
        Some(Surface::Mail)
    } else if any(&[
        "app.slack.com",
        "discord.com",
        "web.whatsapp.com",
        "teams.microsoft.com",
        "messenger.com",
    ]) {
        Some(Surface::Chat)
    } else if any(&[
        "docs.google.com",
        "notion.so",
        "office.com",
        "paper.dropbox.com",
    ]) {
        Some(Surface::Document)
    } else if any(&["github.dev", "vscode.dev", "codesandbox.io", "replit.com"]) {
        Some(Surface::Code)
    } else {
        None
    }
}
/// Coarse hint about what the destination is for. A search box always wins: a mail client's
/// search field is still a query box.
pub fn classify_surface(
    kind: FieldKind,
    app: &str,
    url: &str,
    thread: Option<&ThreadFacts>,
) -> Surface {
    if kind == FieldKind::SearchBox {
        return Surface::Search;
    }
    if thread.is_some() {
        return Surface::Mail;
    }
    surface_of_url(url)
        .or_else(|| surface_of_app(app))
        .unwrap_or(Surface::Other)
}

/// Destination facts for a dump, or `None` when the native side found no focused element.
pub fn destination_facts(dump: &AxDump, thread: Option<&ThreadFacts>) -> Option<DestinationFacts> {
    let rec = dump.focus.clone()?.bounded();
    let kind = classify_kind(&rec);
    let surface = classify_surface(kind, &dump.app, &dump.url, thread);
    let readable = rec.readable && text_role(&rec.role);
    let caret_known = readable && rec.caret.is_some();
    let (before, after) = if readable {
        (rec.before.clone(), rec.after.clone())
    } else {
        (String::new(), String::new())
    };
    // An unreadable caret means the whole text was put in `before`, so nothing follows it.
    let (after, after_clipped) = if caret_known {
        (after, rec.after_clipped)
    } else {
        (String::new(), false)
    };
    Some(DestinationFacts {
        kind,
        surface,
        app: label_of(&dump.app),
        label: label_of(&rec.label),
        readable,
        caret_known,
        before_clipped: readable && rec.before_clipped,
        after_clipped,
        before,
        after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread_extract::AxNode;

    fn dump(app: &str, url: &str, focus: FocusRecord) -> AxDump {
        AxDump {
            app: app.into(),
            title: "t".into(),
            url: url.into(),
            clipped: false,
            nodes: vec![AxNode {
                depth: 0,
                role: "AXWebArea".into(),
                ..AxNode::default()
            }],
            focus: Some(focus),
        }
    }
    fn field(role: &str, label: &str, before: &str, after: &str) -> FocusRecord {
        FocusRecord {
            role: role.into(),
            label: label.into(),
            readable: true,
            caret: Some(before.encode_utf16().count() as u32),
            before: before.into(),
            after: after.into(),
            ..FocusRecord::default()
        }
    }

    #[test]
    fn field_role_comes_from_ax_role_subrole_and_name() {
        let k = |r: FocusRecord| classify_kind(&r.bounded());
        assert_eq!(
            k(field("AXTextField", "Search", "lofi", "")),
            FieldKind::SearchBox
        );
        let mut s = field("AXTextField", "", "", "");
        s.subrole = "AXSearchField".into();
        assert_eq!(k(s), FieldKind::SearchBox);
        assert_eq!(
            k(field("AXComboBox", "Search query", "", "")),
            FieldKind::SearchBox
        );
        assert_eq!(
            k(field("AXTextField", "Subject", "Budget", "")),
            FieldKind::SingleLine
        );
        assert_eq!(
            k(field("AXTextArea", "Message Body", "Hi", "")),
            FieldKind::MultiLine
        );
        // A one-line text area is still an editor; a text field holding newlines is multi-line.
        assert_eq!(
            k(field("AXTextField", "Notes", "a\nb", "")),
            FieldKind::MultiLine
        );
        assert_eq!(k(field("AXButton", "Send", "", "")), FieldKind::Unknown);
    }

    #[test]
    fn surface_is_a_hint_from_url_app_thread_and_a_search_box_wins() {
        let s = |kind, app, url| classify_surface(kind, app, url, None);
        let m = FieldKind::MultiLine;
        assert_eq!(
            s(m, "com.google.Chrome", "https://mail.yahoo.com/d/folders/1"),
            Surface::Mail
        );
        assert_eq!(
            s(
                m,
                "com.google.Chrome",
                "https://mail.google.com/mail/u/0/#inbox"
            ),
            Surface::Mail
        );
        assert_eq!(s(m, "com.tinyspeck.slackmacgap", ""), Surface::Chat);
        assert_eq!(s(m, "com.microsoft.Word", ""), Surface::Document);
        assert_eq!(s(m, "com.apple.iWork.Pages", ""), Surface::Document);
        assert_eq!(s(m, "com.microsoft.VSCode", ""), Surface::Code);
        assert_eq!(s(m, "com.apple.dt.Xcode", ""), Surface::Code);
        assert_eq!(s(m, "com.example.Unknown", ""), Surface::Other);
        // A lookalike host is not the real one.
        assert_eq!(
            s(
                m,
                "com.google.Chrome",
                "https://mail.yahoo.com.evil.invalid/"
            ),
            Surface::Other
        );
        assert_eq!(
            s(
                FieldKind::SearchBox,
                "com.google.Chrome",
                "https://mail.google.com/"
            ),
            Surface::Search
        );
    }

    #[test]
    fn destination_carries_caret_side_text_bounded_and_clean() {
        let mut rec = field(
            "AXTextArea",
            "Document",
            &"é".repeat(MAX_BEFORE),
            &"x".repeat(MAX_AFTER * 2),
        );
        rec.before.insert_str(0, "\u{0}\u{7}");
        let d = destination_facts(&dump("com.microsoft.Word", "", rec), None).unwrap();
        assert!(d.before.len() <= MAX_BEFORE && d.after.len() <= MAX_AFTER);
        assert!(d.before_clipped && d.after_clipped);
        assert!(!d.before.contains('\0') && !d.before.contains('\u{7}'));
        // The nearest text is the part kept: the tail before the cursor, the head after it.
        assert!(d.before.ends_with('é'));
        assert!(d.caret_known && d.readable);
    }

    #[test]
    fn unreadable_or_non_text_focus_never_leaks_text_and_caret_gaps_are_flagged() {
        let mut rec = field("AXTextArea", "Canvas", "typed text", "");
        rec.readable = false;
        let d = destination_facts(&dump("com.microsoft.Word", "", rec), None).unwrap();
        assert!(!d.readable && !d.caret_known);
        assert!(d.before.is_empty() && d.after.is_empty());
        let mut rec = field("AXButton", "Send", "", "");
        rec.readable = true;
        let d = destination_facts(&dump("com.example.App", "", rec), None).unwrap();
        assert_eq!(d.kind, FieldKind::Unknown);
        assert!(!d.readable);
        // No caret: the text sits before an assumed end-of-text cursor.
        let mut rec = field("AXTextField", "Search", "lo", "");
        rec.caret = None;
        let d = destination_facts(
            &dump("com.google.Chrome", "https://www.youtube.com/", rec),
            None,
        )
        .unwrap();
        assert!(d.readable && !d.caret_known && d.after.is_empty());
        assert_eq!(d.before, "lo");
        // A record that claims a secure or password field is never forwarded.
        let mut secure = field("AXTextField", "Password", "hunter2", "");
        secure.subrole = "AXSecureTextField".into();
        let d = destination_facts(&dump("com.example.App", "", secure), None).unwrap();
        assert!(!d.readable && d.before.is_empty());
        let named = field("AXTextField", "Your password", "hunter2", "");
        let d = destination_facts(&dump("com.example.App", "", named), None).unwrap();
        assert!(!d.readable && d.before.is_empty());
        // No focused element, no destination.
        let mut none = dump("com.example.App", "", FocusRecord::default());
        none.focus = None;
        assert!(destination_facts(&none, None).is_none());
    }
}
