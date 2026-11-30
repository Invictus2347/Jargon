//! Message blocks: sender, time, recipients and body, by Gmail's DOM classes when the
//! browser exposes them and by header shape otherwise.
use super::blocks::{blocks_of, Block, Ctx};
use super::text::{
    field, find_email, is_quote_intro, looks_like_name, looks_like_time, strip_quoted,
};
use std::ops::Range;

#[derive(Clone, Debug, Default)]
pub(super) struct Raw {
    pub(super) first: usize,
    pub(super) last: usize,
    pub(super) name: Option<String>,
    pub(super) email: Option<String>,
    pub(super) sent: Option<String>,
    pub(super) recipients: Option<String>,
    pub(super) body: Vec<String>,
    pub(super) draft: bool,
    pub(super) snippet_only: bool,
}
/// `Name <addr>` or bare `<addr>`. A name is accepted only when the address is bracketed,
/// so a sentence that merely ends in an address is never a header.
pub(super) fn parse_sender(text: &str) -> Option<(Option<String>, String)> {
    let t = text.trim();
    if t.len() > 160 {
        return None;
    }
    let range = find_email(t)?;
    let email = t[range.clone()].to_owned();
    let lead = t[..range.start].trim_end();
    let wrapped = lead.ends_with(['<', '(']);
    let before = lead
        .trim_end_matches(['<', '('])
        .trim()
        .trim_matches('"')
        .trim();
    let after = t[range.end..].trim().trim_matches(['>', ')', '"']).trim();
    if !after.is_empty() {
        return None;
    }
    if before.is_empty() {
        return Some((None, email));
    }
    (wrapped && looks_like_name(before)).then(|| (Some(before.to_owned()), email))
}
fn clean_recipients(text: &str) -> Option<String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let body = if lower.starts_with("to:") || lower.starts_with("to ") {
        &t[3..]
    } else {
        t
    };
    field(body)
}
fn header_meta(blocks: &[Block], from: usize) -> (Option<String>, Option<String>, usize) {
    let (mut sent, mut recipients, mut used) = (None, None, 0);
    for b in blocks.iter().skip(from).take(4) {
        let t = b.text.trim();
        let lower = t.to_ascii_lowercase();
        let to_line = (lower.starts_with("to ") || lower.starts_with("to:")) && t.len() <= 140;
        if recipients.is_none() && to_line {
            recipients = clean_recipients(t);
        } else if sent.is_none() && looks_like_time(t) {
            sent = field(t);
        } else {
            break;
        }
        used += 1;
    }
    (sent, recipients, used)
}
/// Messages by header shape, for pages whose DOM classes are not exposed.
pub(super) fn raw_by_headers(ctx: &Ctx) -> Vec<Raw> {
    let blocks = blocks_of(ctx, 0..ctx.d.nodes.len(), true, false);
    let mut headers: Vec<(usize, Raw, usize)> = Vec::new(); // (block index, raw, next body block)
    let mut i = 0;
    while i < blocks.len() {
        let t = blocks[i].text.as_str();
        let single = parse_sender(t).filter(|_| !is_quote_intro(t));
        let split = (single.is_none() && looks_like_name(t) && !looks_like_time(t))
            .then(|| blocks.get(i + 1))
            .flatten()
            .filter(|n| {
                let u = n.text.trim();
                (u.starts_with('<') || u.starts_with('(')) && find_email(u).is_some()
            })
            .and_then(|n| parse_sender(&n.text).map(|(_, e)| (Some(t.trim().to_owned()), e)));
        let (parsed, consumed) = match (single, split) {
            (Some(s), _) => (Some(s), 1),
            (None, Some(s)) => (Some(s), 2),
            _ => (None, 1),
        };
        let meta = parsed.as_ref().map(|_| header_meta(&blocks, i + consumed));
        // A real message header always carries a time or recipients line; this keeps quoted
        // signatures and addresses inside a body from becoming messages of their own.
        if let (Some((name, email)), Some((sent, recipients, used))) = (parsed, meta) {
            let depth = ctx.d.nodes[blocks[i].first].depth;
            let reference = headers.first().map(|h| ctx.d.nodes[h.1.first].depth);
            let after_quote = i > 0 && is_quote_intro(&blocks[i - 1].text);
            // Real headers share one template and one depth; a header-shaped line nested
            // deeper, or straight after "On ... wrote:", belongs to quoted history.
            if (sent.is_none() && recipients.is_none())
                || after_quote
                || reference.is_some_and(|r| depth.abs_diff(r) > 1)
            {
                i += 1;
                continue;
            }
            headers.push((
                i,
                Raw {
                    first: blocks[i].first,
                    name,
                    email: Some(email),
                    sent,
                    recipients,
                    ..Raw::default()
                },
                i + consumed + used,
            ));
            i += consumed + used;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (k, (_, mut raw, body_from)) in headers.iter().cloned().enumerate() {
        let node_end = headers.get(k + 1).map_or(ctx.d.nodes.len(), |h| h.1.first);
        let node_start = blocks
            .get(body_from)
            .map_or(node_end, |b| b.first)
            .min(node_end);
        raw.last = node_end.saturating_sub(1);
        let lines = blocks_of(ctx, node_start..node_end, true, true)
            .into_iter()
            .map(|b| b.text)
            .collect();
        raw.body = strip_quoted(lines).0;
        raw.snippet_only = raw.body.is_empty();
        out.push(raw);
    }
    out
}
/// Messages by Gmail's DOM classes (`adn` message, `gD` sender, `go` address, `g3` time,
/// `g2` recipients, `a3s` body, `gmail_quote` quoted history, `y2` collapsed snippet).
pub(super) fn raw_by_gmail_classes(ctx: &Ctx) -> Vec<Raw> {
    const QUOTE: [&str; 3] = ["gmail_quote", "gmail_extra", "yj6qo"];
    let n = ctx.d.nodes.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if !ctx.d.nodes[i].has_class("adn") {
            i += 1;
            continue;
        }
        let range = ctx.subtree(i);
        i = range.end;
        let mut raw = Raw {
            first: range.start,
            last: range.end.saturating_sub(1),
            ..Raw::default()
        };
        let mut body_roots: Vec<usize> = Vec::new();
        let mut snippet = None;
        for j in range.clone() {
            let node = &ctx.d.nodes[j];
            if node.has_class("gD") && raw.name.is_none() {
                raw.name = field(&ctx.text_of(j));
            } else if node.has_class("go") && raw.email.is_none() {
                let text = ctx.text_of(j);
                raw.email = find_email(&text).map(|r| text[r].to_owned());
            } else if node.has_class("g3") && raw.sent.is_none() {
                raw.sent = field(&ctx.text_of(j));
            } else if node.has_class("g2") && raw.recipients.is_none() {
                raw.recipients = clean_recipients(&ctx.text_of(j));
            } else if node.has_class("a3s")
                && !body_roots.iter().any(|r| ctx.subtree(*r).contains(&j))
            {
                body_roots.push(j);
            } else if node.has_class("y2") && snippet.is_none() {
                snippet = field(&ctx.text_of(j));
            }
        }
        if raw.email.is_none() {
            if let Some(name) = &raw.name {
                if let Some(r) = find_email(name) {
                    raw.email = Some(name[r].to_owned());
                }
            }
        }
        raw.draft = raw
            .name
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case("draft"));
        let mut quoted_ranges: Vec<Range<usize>> = Vec::new();
        for r in &body_roots {
            for j in ctx.subtree(*r) {
                if QUOTE.iter().any(|c| ctx.d.nodes[j].has_class(c))
                    && !quoted_ranges.iter().any(|q| q.contains(&j))
                {
                    quoted_ranges.push(ctx.subtree(j));
                }
            }
        }
        let mut lines: Vec<String> = Vec::new();
        for r in &body_roots {
            let kept = ctx
                .subtree(*r)
                .filter(|j| !quoted_ranges.iter().any(|q| q.contains(j)));
            lines.extend(
                blocks_of(ctx, kept, false, true)
                    .into_iter()
                    .map(|b| b.text),
            );
        }
        let (kept, _) = strip_quoted(lines);
        raw.body = kept;
        if body_roots.is_empty() {
            raw.snippet_only = true;
            raw.body = snippet.into_iter().collect();
        }
        out.push(raw);
    }
    out
}
