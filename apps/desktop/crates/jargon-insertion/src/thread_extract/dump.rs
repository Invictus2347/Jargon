//! The line-oriented dump the native walker writes, and its parser.
use super::{DUMP_MAGIC, MAX_NODES};
use crate::destination::FocusRecord;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AxNode {
    pub depth: u16,
    pub role: String,
    pub subrole: String,
    pub focused: bool,
    pub dom_id: String,
    pub classes: Vec<String>,
    /// Value, else title, for text roles; empty for containers.
    pub text: String,
    /// AXDescription, kept for labels such as a compose box's accessible name.
    pub label: String,
}
impl AxNode {
    pub(super) fn has_class(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }
    pub(super) fn is_text(&self) -> bool {
        matches!(
            self.role.as_str(),
            "AXStaticText" | "AXHeading" | "AXTextArea" | "AXTextField"
        )
    }
    pub(super) fn is_editable_role(&self) -> bool {
        matches!(self.role.as_str(), "AXTextArea" | "AXTextField")
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AxDump {
    pub app: String,
    pub title: String,
    pub url: String,
    pub clipped: bool,
    pub nodes: Vec<AxNode>,
    /// The focused element and the text around its cursor, when the native side read one.
    pub focus: Option<FocusRecord>,
}
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}
impl AxDump {
    /// Wire format written by the native walker: a magic line, `app`/`title`/`url`/`clipped`
    /// header lines, then one tab-separated `n` record per node.
    pub fn parse(raw: &str) -> Option<Self> {
        let mut lines = raw.lines();
        if lines.next()? != DUMP_MAGIC {
            return None;
        }
        let mut dump = AxDump::default();
        for line in lines {
            let mut fields = line.split('\t');
            match fields.next()? {
                "app" => dump.app = unescape(fields.next().unwrap_or("")),
                "title" => dump.title = unescape(fields.next().unwrap_or("")),
                "url" => dump.url = unescape(fields.next().unwrap_or("")),
                "clipped" => dump.clipped = fields.next() == Some("1"),
                "focus" => {
                    let f: Vec<&str> = fields.collect();
                    if f.len() >= 10 {
                        let number = |s: &str| s.parse::<u32>().ok();
                        dump.focus = Some(
                            FocusRecord {
                                role: unescape(f[0]),
                                subrole: unescape(f[1]),
                                label: unescape(f[2]),
                                total_chars: number(f[3]),
                                caret: number(f[4]),
                                readable: f[5] == "1",
                                before_clipped: f[6] == "1",
                                after_clipped: f[7] == "1",
                                before: unescape(f[8]),
                                after: unescape(f[9]),
                            }
                            .bounded(),
                        );
                    }
                }
                "n" => {
                    if dump.nodes.len() >= MAX_NODES {
                        dump.clipped = true;
                        break;
                    }
                    let f: Vec<&str> = fields.collect();
                    if f.len() < 8 {
                        continue;
                    }
                    let Ok(depth) = f[0].parse::<u16>() else {
                        continue;
                    };
                    dump.nodes.push(AxNode {
                        depth,
                        role: unescape(f[1]),
                        subrole: unescape(f[2]),
                        focused: f[3].contains('F'),
                        dom_id: unescape(f[4]),
                        classes: unescape(f[5])
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect(),
                        text: unescape(f[6]),
                        label: unescape(f[7]),
                    });
                }
                _ => {}
            }
        }
        Some(dump)
    }
    pub fn encode(&self) -> String {
        let mut out = format!(
            "{DUMP_MAGIC}\napp\t{}\ntitle\t{}\nurl\t{}\nclipped\t{}\n",
            escape(&self.app),
            escape(&self.title),
            escape(&self.url),
            u8::from(self.clipped)
        );
        if let Some(f) = &self.focus {
            let number = |n: Option<u32>| n.map_or_else(|| "-".to_owned(), |n| n.to_string());
            out.push_str(&format!(
                "focus\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape(&f.role),
                escape(&f.subrole),
                escape(&f.label),
                number(f.total_chars),
                number(f.caret),
                u8::from(f.readable),
                u8::from(f.before_clipped),
                u8::from(f.after_clipped),
                escape(&f.before),
                escape(&f.after)
            ));
        }
        for n in &self.nodes {
            out.push_str(&format!(
                "n\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                n.depth,
                escape(&n.role),
                escape(&n.subrole),
                if n.focused { "F" } else { "-" },
                escape(&n.dom_id),
                escape(&n.classes.join(" ")),
                escape(&n.text),
                escape(&n.label)
            ));
        }
        out
    }
}
