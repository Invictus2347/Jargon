//! Choosing the reply target and rendering a bounded transcript, or flat window text when
//! the window is not a thread.
use super::blocks::{blocks_of, Ctx};
use super::messages::Raw;
use super::text::{clip, collapse_ws, field, find_email};
use super::{
    AxDump, ExcerptMessage, Participant, Rendered, SourceKind, TargetBasis, TargetMessage,
    ThreadFacts, BODY_PREFIX, MAX_FIELD, MAX_PARTICIPANTS, MAX_RENDER_CEILING, MIN_RENDER_BYTES,
    SPARSE_BODY_CHARS,
};

/// Size limits derived from one transcript budget, so a small-context route gets a smaller,
/// still well-formed transcript instead of an over-long request it cannot send.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    render: usize,
    target: usize,
    other: usize,
    snippet: usize,
    flat: usize,
    /// Carry the excerpt in the structured facts as well as in the text.
    excerpt_facts: bool,
}
impl Limits {
    pub(super) fn new(render_bytes: usize) -> Self {
        let render = render_bytes.clamp(MIN_RENDER_BYTES, MAX_RENDER_CEILING);
        Self {
            render,
            target: (render * 45 / 100).min(2600),
            other: (render / 8).min(800),
            snippet: (render / 28).clamp(60, 200),
            flat: render.min(5 * 1024),
            excerpt_facts: render >= 4096,
        }
    }
}

struct Msg {
    raw: Raw,
    from_user: bool,
}
fn account_from_title(title: &str) -> Option<String> {
    title
        .split(" - ")
        .filter_map(|part| find_email(part).map(|r| part[r].to_owned()))
        .next()
}
pub(super) fn is_gmail(d: &AxDump) -> bool {
    d.url.contains("mail.google.com")
        || d.title.trim_end().ends_with(" - Gmail")
        || d.title.trim() == "Gmail"
}
fn subject_for(ctx: &Ctx, first_header: usize, gmail: bool) -> Option<String> {
    let heading = (0..first_header).rev().find_map(|i| {
        let n = &ctx.d.nodes[i];
        let hit = n.has_class("hP") || (n.role == "AXHeading" && !n.text.trim().is_empty());
        hit.then(|| field(&ctx.text_of(i))).flatten()
    });
    heading.or_else(|| {
        if !gmail {
            return None;
        }
        let first = ctx.d.title.split(" - ").next()?.trim();
        let generic = [
            "inbox", "sent", "drafts", "starred", "spam", "trash", "all mail",
        ];
        let lower = first.to_ascii_lowercase();
        (!first.is_empty()
            && !generic.iter().any(|g| lower.starts_with(g))
            && find_email(first).is_none())
        .then(|| clip(first, MAX_FIELD))
    })
}
fn same_person(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y))
}
fn participants_of(msgs: &[Msg], user: Option<&str>) -> Vec<Participant> {
    let mut out: Vec<Participant> = Vec::new();
    let mut add = |name: Option<String>, email: Option<String>, is_user: bool| {
        // A bare first name in a "to" line is the same person as a full name already listed.
        let first_name_of_known = email.is_none()
            && name.as_deref().is_some_and(|n| {
                out.iter().any(|p| {
                    p.name.as_deref().is_some_and(|full| {
                        full.split_whitespace()
                            .next()
                            .is_some_and(|first| first.eq_ignore_ascii_case(n))
                    })
                })
            });
        let known = first_name_of_known
            || out.iter().any(|p| {
                same_person(p.email.as_deref(), email.as_deref())
                    || same_person(p.name.as_deref(), name.as_deref())
            });
        if !known && (name.is_some() || email.is_some()) && out.len() < MAX_PARTICIPANTS {
            out.push(Participant {
                name,
                email,
                is_user,
            });
        }
    };
    if let Some(u) = user {
        add(None, Some(u.to_owned()), true);
    }
    for m in msgs {
        if m.from_user {
            continue;
        }
        add(m.raw.name.clone(), m.raw.email.clone(), false);
    }
    for m in msgs {
        for r in m.raw.recipients.iter() {
            for part in r.split(',') {
                let name = part.trim();
                if name.is_empty() || name.eq_ignore_ascii_case("me") || name.len() > 60 {
                    continue;
                }
                let email = find_email(name).map(|range| name[range].to_owned());
                let label = email.is_none().then(|| name.to_owned());
                add(label, email, false);
            }
        }
    }
    out
}
fn body_text(raw: &Raw) -> String {
    raw.body.join("\n")
}
fn who(name: &Option<String>, email: &Option<String>, from_user: bool) -> String {
    let mut s = match (name, email) {
        (Some(n), Some(e)) => format!("{n} <{e}>"),
        (Some(n), None) => n.clone(),
        (None, Some(e)) => e.clone(),
        (None, None) => "unknown sender".into(),
    };
    if from_user {
        s.push_str(" (you)");
    }
    s
}
fn prefixed(body: &str) -> String {
    if body.trim().is_empty() {
        return format!("{BODY_PREFIX}(no readable text)");
    }
    body.lines()
        .map(|l| format!("{BODY_PREFIX}{l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn marker(basis: TargetBasis) -> &'static str {
    match basis {
        TargetBasis::FocusedMessage => " [REPLY TARGET: the message the user has open]",
        TargetBasis::ReplyBox => " [REPLY TARGET: the message the user's reply box is under]",
        TargetBasis::LatestMessage => " [REPLY TARGET: the latest message]",
    }
}
pub(super) fn assemble(ctx: &Ctx, raws: Vec<Raw>, gmail: bool, lim: Limits) -> Option<Rendered> {
    let user = if gmail {
        account_from_title(&ctx.d.title)
    } else {
        None
    };
    let first_header = raws.first().map_or(0, |r| r.first);
    let msgs: Vec<Msg> = raws
        .into_iter()
        .filter(|r| !r.draft)
        .map(|raw| {
            let me = raw
                .name
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case("me"))
                || same_person(raw.email.as_deref(), user.as_deref());
            Msg { raw, from_user: me }
        })
        .collect();
    let total = msgs.len();
    if total == 0 {
        return None;
    }
    let body_chars: usize = msgs.iter().map(|m| body_text(&m.raw).chars().count()).sum();
    if body_chars < SPARSE_BODY_CHARS {
        return None;
    }
    let (target, basis) = reply_target(ctx, &msgs);
    let complete = !ctx.d.clipped;
    let subject = subject_for(ctx, first_header, gmail);
    let participants = participants_of(&msgs, user.as_deref());
    let header = thread_header(
        gmail,
        total,
        complete,
        subject.as_deref(),
        user.as_deref(),
        &participants,
    );
    let target_body = clip(&body_text(&msgs[target].raw), lim.target);
    let used = header.len() + 80 + render_cost(&target_body);
    let keep = nearest_that_fit(&msgs, target, used, lim);
    let omitted = (total - 1 - keep.len()) as u32;

    let mut text = header;
    if omitted > 0 {
        text.push_str(&format!(
            "({omitted} other message{} omitted for length)\n",
            if omitted == 1 { "" } else { "s" }
        ));
    }
    let mut targeted = false;
    for (i, body) in keep.iter().map(|(i, b)| (*i, b.as_str())) {
        if !targeted && i > target {
            push_message(&mut text, &msgs, target, &target_body, marker(basis));
            targeted = true;
        }
        push_message(&mut text, &msgs, i, body, "");
    }
    if !targeted {
        push_message(&mut text, &msgs, target, &target_body, marker(basis));
    }

    let t = &msgs[target];
    let excerpt_from = if lim.excerpt_facts {
        keep.len().saturating_sub(8)
    } else {
        keep.len()
    };
    let facts = ThreadFacts {
        source: if gmail {
            SourceKind::Gmail
        } else {
            SourceKind::MailThread
        },
        subject,
        user: user.clone(),
        target: TargetMessage {
            index: (target + 1) as u32,
            sender_name: t.raw.name.clone(),
            sender_email: t.raw.email.clone(),
            sent: t.raw.sent.clone(),
            recipients: t.raw.recipients.clone(),
            from_user: t.from_user,
            collapsed: t.raw.snippet_only,
            body: target_body,
        },
        basis,
        excerpt: keep[excerpt_from..]
            .iter()
            .map(|(i, body)| {
                let m = &msgs[*i];
                ExcerptMessage {
                    index: (*i + 1) as u32,
                    sender_name: m.raw.name.clone(),
                    sender_email: m.raw.email.clone(),
                    sent: m.raw.sent.clone(),
                    from_user: m.from_user,
                    snippet: clip(body, lim.snippet),
                }
            })
            .collect(),
        participants,
        total_messages: total as u32,
        omitted_messages: omitted,
        complete,
    };
    Some(Rendered {
        truncated: omitted > 0 || !complete,
        text,
        facts: Some(facts),
        destination: None,
    })
}
/// The message the reply answers: the one holding the focused element, else the one just
/// above the reply box being typed in, else the last.
fn reply_target(ctx: &Ctx, msgs: &[Msg]) -> (usize, TargetBasis) {
    let focus_node = ctx.focus;
    let focused = focus_node.filter(|f| !ctx.editable(*f)).and_then(|f| {
        msgs.iter()
            .position(|m| (m.raw.first..=m.raw.last).contains(&f))
    });
    // A reply box the user is typing in answers the message just above it, which is not the
    // last one when the box was opened inline under an older message.
    let reply_box = focus_node
        .filter(|f| ctx.editable(*f))
        .and_then(|f| msgs.iter().rposition(|m| m.raw.first < f));
    match (focused, reply_box) {
        (Some(i), _) => (i, TargetBasis::FocusedMessage),
        (None, Some(i)) => (i, TargetBasis::ReplyBox),
        (None, None) => (msgs.len() - 1, TargetBasis::LatestMessage),
    }
}
/// Header lines that precede the messages: source, count, subject, account, participants.
fn thread_header(
    gmail: bool,
    total: usize,
    complete: bool,
    subject: Option<&str>,
    user: Option<&str>,
    participants: &[Participant],
) -> String {
    let mut header = format!(
        "Email thread ({}) - {} message{}{}\n",
        if gmail { "Gmail" } else { "mail" },
        total,
        if total == 1 { "" } else { "s" },
        if complete {
            ""
        } else {
            ", window text was cut short so newer messages may be missing"
        }
    );
    if let Some(s) = subject {
        header.push_str(&format!("Subject: {s}\n"));
    }
    if let Some(u) = user {
        header.push_str(&format!("You (the person replying): {u}\n"));
    }
    let people: Vec<String> = participants
        .iter()
        .map(|p| who(&p.name, &p.email, p.is_user))
        .collect();
    if !people.is_empty() {
        header.push_str(&format!("Participants: {}\n", people.join("; ")));
    }
    header
}
/// Rendered size of one message body, with its prefixes and header line.
fn render_cost(body: &str) -> usize {
    body.len() + 2 * body.lines().count().max(1) + 200
}
/// The other messages, nearest the target first, that fit the transcript budget after
/// `used` bytes; returned in thread order with their clipped bodies.
fn nearest_that_fit(
    msgs: &[Msg],
    target: usize,
    mut used: usize,
    lim: Limits,
) -> Vec<(usize, String)> {
    let mut order: Vec<usize> = (0..msgs.len()).filter(|i| *i != target).collect();
    order.sort_by_key(|i| (i.abs_diff(target), *i > target));
    let mut keep: Vec<(usize, String)> = Vec::new();
    for i in order {
        let m = &msgs[i];
        let limit = if m.raw.snippet_only {
            lim.snippet
        } else {
            lim.other
        };
        let body = clip(&body_text(&m.raw), limit);
        if used + render_cost(&body) > lim.render {
            continue;
        }
        used += render_cost(&body);
        keep.push((i, body));
    }
    keep.sort_by_key(|(i, _)| *i);
    keep
}
/// One message: a header line, then its body with every line prefixed.
fn push_message(text: &mut String, msgs: &[Msg], i: usize, body: &str, marker: &str) {
    let m = &msgs[i];
    text.push_str(&format!(
        "--- Message {} of {}{marker} From: {}",
        i + 1,
        msgs.len(),
        who(&m.raw.name, &m.raw.email, m.from_user)
    ));
    if let Some(s) = &m.raw.sent {
        text.push_str(&format!(" | Sent: {s}"));
    }
    if let Some(r) = &m.raw.recipients {
        text.push_str(&format!(" | To: {r}"));
    }
    if m.raw.snippet_only {
        text.push_str(" | collapsed, preview only");
    }
    text.push('\n');
    text.push_str(&prefixed(body));
    text.push('\n');
}

/// Windows that are not a recognizable thread: their text, bounded to the END of the window
/// (latest content last).
pub(super) fn flat(ctx: &Ctx, lim: Limits) -> Option<Rendered> {
    let blocks = blocks_of(ctx, 0..ctx.d.nodes.len(), false, true);
    let mut kept: Vec<&str> = Vec::new();
    let mut used = 0;
    let mut cut = ctx.d.clipped;
    for b in blocks.iter().rev() {
        let cost = b.text.len() + 1;
        if used + cost > lim.flat {
            cut = true;
            break;
        }
        kept.push(&b.text);
        used += cost;
    }
    kept.reverse();
    if kept.is_empty() {
        return None;
    }
    let mut seen: Vec<&str> = Vec::new();
    for k in kept {
        if seen.last() != Some(&k) {
            seen.push(k);
        }
    }
    let mut text = String::new();
    if !ctx.d.title.trim().is_empty() {
        text.push_str(&format!(
            "Window: {}\n",
            clip(&collapse_ws(&ctx.d.title), MAX_FIELD)
        ));
    }
    text.push_str(&seen.join("\n"));
    Some(Rendered {
        text,
        facts: None,
        destination: None,
        truncated: cut,
    })
}
