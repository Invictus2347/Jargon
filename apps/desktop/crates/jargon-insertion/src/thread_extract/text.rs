//! String helpers shared by block grouping and message parsing.
use super::MAX_FIELD;
use std::ops::Range;

pub(super) fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = text[..end]
        .rfind(char::is_whitespace)
        .filter(|at| *at > end / 2)
        .unwrap_or(end);
    format!("{} [...]", text[..cut].trim_end())
}
pub(super) fn field(text: &str) -> Option<String> {
    let t = collapse_ws(text);
    (!t.is_empty()).then(|| clip(&t, MAX_FIELD))
}
pub(super) fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn is_email_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}
/// Byte range of the first plausible email address.
pub(super) fn find_email(text: &str) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find('@') {
        let at = from + at;
        let start = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_email_char(*c))
            .last()
            .map(|(i, _)| i);
        let mut end = at + 1;
        while end < bytes.len() && (is_email_char(bytes[end] as char) && bytes[end].is_ascii()) {
            end += 1;
        }
        let domain = &text[at + 1..end];
        let domain = domain.trim_end_matches(['.', '-']);
        end = at + 1 + domain.len();
        if let Some(start) = start {
            if start < at && domain.contains('.') && !domain.starts_with('.') {
                return Some(start..end);
            }
        }
        from = at + 1;
        if from >= text.len() {
            break;
        }
    }
    None
}
fn month_token(word: &str) -> bool {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let w = word
        .trim_matches(|c: char| !c.is_ascii_alphabetic())
        .to_ascii_lowercase();
    w.len() >= 3 && MONTHS.iter().any(|m| w.starts_with(m))
}
fn has_clock(text: &str) -> bool {
    let b = text.as_bytes();
    (1..b.len().saturating_sub(2)).any(|i| {
        b[i] == b':'
            && b[i - 1].is_ascii_digit()
            && b[i + 1].is_ascii_digit()
            && b[i + 2].is_ascii_digit()
    })
}
pub(super) fn looks_like_time(text: &str) -> bool {
    const FILLER: [&str; 30] = [
        "am",
        "pm",
        "at",
        "ago",
        "day",
        "days",
        "hour",
        "hours",
        "minute",
        "minutes",
        "min",
        "mins",
        "hr",
        "hrs",
        "yesterday",
        "today",
        "now",
        "just",
        "gmt",
        "utc",
        "est",
        "edt",
        "pst",
        "pdt",
        "cst",
        "cdt",
        "mst",
        "mdt",
        "of",
        "on",
    ];
    const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let t = text.trim();
    if t.is_empty() || t.len() > 70 || t.contains('@') {
        return false;
    }
    let words: Vec<String> = t
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | '.'))
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    let mut anchored = false;
    for w in &words {
        let numeric = w.chars().any(|c| c.is_ascii_digit()) && w.len() <= 12;
        let weekday = WEEKDAYS.iter().any(|d| w.starts_with(d)) && w.len() <= 9;
        let month = month_token(w);
        anchored |= numeric || month || weekday || w == "yesterday" || w == "now";
        if !(numeric || weekday || month || FILLER.contains(&w.as_str())) {
            return false;
        }
    }
    anchored
        && (has_clock(t)
            || words.iter().any(|w| month_token(w))
            || words
                .iter()
                .any(|w| matches!(w.as_str(), "ago" | "yesterday" | "now")))
}
pub(super) fn looks_like_name(text: &str) -> bool {
    let t = text.trim();
    let words = t.split_whitespace().count();
    !t.is_empty()
        && t.len() <= 60
        && words <= 6
        && !t.contains('@')
        && !t.contains(':')
        && !t.ends_with(['.', '?', '!', ','])
        && t.chars().filter(|c| c.is_ascii_digit()).count() <= 2
}
/// Quote attributions that start an older, quoted message inside a body.
pub(super) fn is_quote_intro(line: &str) -> bool {
    let t = line.trim();
    let lower = t.to_ascii_lowercase();
    if t.len() > 260 {
        return false;
    }
    (lower.starts_with("on ") && (lower.ends_with("wrote:") || lower.ends_with("writes:")))
        || (lower.ends_with(" wrote:") && lower.contains('@'))
        || lower.starts_with("-----original message")
        || lower.starts_with("---------- forwarded message")
        || (lower.starts_with("le ") && lower.ends_with("a \u{e9}crit :"))
}
/// Splits body lines at the first quoted history; returns (kept, quote_was_present).
pub(super) fn strip_quoted(lines: Vec<String>) -> (Vec<String>, bool) {
    let mut kept = Vec::new();
    let mut quoted = false;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        let outlook_header = t.starts_with("From:")
            && lines[i + 1..].iter().take(3).any(|l| {
                l.trim_start().starts_with("Sent:") || l.trim_start().starts_with("Date:")
            });
        if is_quote_intro(t) || outlook_header {
            quoted = true;
            break;
        }
        if t.starts_with('>') {
            quoted = true;
            continue;
        }
        kept.push(line.clone());
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    (kept, quoted)
}
pub(super) fn join_inline(parts: &[&str]) -> String {
    let mut out = String::new();
    for part in parts {
        if part.is_empty() {
            continue;
        }
        let glue = out.is_empty()
            || out.ends_with(char::is_whitespace)
            || part.starts_with(char::is_whitespace)
            || part.starts_with(['.', ',', ';', ':', '!', '?', ')', ']', '\'', '"'])
            || out.ends_with(['(', '[', '@', '/']);
        if !glue {
            out.push(' ');
        }
        out.push_str(part);
    }
    out.trim().to_owned()
}
