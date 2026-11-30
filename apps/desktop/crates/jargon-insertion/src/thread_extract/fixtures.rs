//! Invented mail threads. Every fixture under `fixtures/threads/*.ax` is invented:
//! fictional people, `example.invalid` addresses, no real mail. They describe the shape of an
//! accessibility tree, not captured output, so they prove the extractor's logic and not that a
//! given browser exposes Gmail this way (that is a device check).
//!
//! Fixture format: `# key: value` metadata lines, then one node per line, two spaces of
//! indent per depth: `Role[/Subrole] [.class]... [#id] [*] ["text"]`, where `*` marks the
//! focused element and the quoted text uses `\n` and `\"` escapes.
use super::*;
use crate::destination::FocusRecord;
use messages::parse_sender;
use text::{looks_like_time, strip_quoted};

fn unquote(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(o) => {
                    out.push('\\');
                    out.push(o)
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
struct Fixture {
    dump: AxDump,
    expect: Vec<(String, String)>,
}
fn parse_fixture(source: &str) -> Fixture {
    let mut dump = AxDump::default();
    let mut expect = Vec::new();
    for line in source.lines() {
        if let Some(meta) = line.strip_prefix("# ") {
            let (key, value) = meta.split_once(':').expect("metadata needs a colon");
            let (key, value) = (key.trim(), value.trim());
            match key {
                "app" => dump.app = value.into(),
                "title" => dump.title = value.into(),
                "url" => dump.url = value.into(),
                "clipped" => dump.clipped = value == "true",
                _ => expect.push((key.into(), value.into())),
            }
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        assert!(indent % 2 == 0, "odd indent: {line}");
        let mut rest = line.trim_start();
        let mut node = AxNode {
            depth: (indent / 2) as u16,
            ..AxNode::default()
        };
        let text = rest.find('"').map(|at| {
            let t = rest[at + 1..].strip_suffix('"').expect("closing quote");
            rest = rest[..at].trim_end();
            unquote(t)
        });
        let mut words = rest.split_whitespace();
        let role = words.next().expect("role");
        match role.split_once('/') {
            Some((r, s)) => {
                node.role = r.into();
                node.subrole = s.into();
            }
            None => node.role = role.into(),
        }
        for w in words {
            if let Some(c) = w.strip_prefix('.') {
                node.classes.push(c.into());
            } else if let Some(id) = w.strip_prefix('#') {
                node.dom_id = id.into();
            } else if w == "*" {
                node.focused = true;
            } else {
                panic!("unknown token {w} in {line}");
            }
        }
        node.text = text.unwrap_or_default();
        dump.nodes.push(node);
    }
    Fixture { dump, expect }
}
fn check(name: &str, fixture: &Fixture) {
    let extracted = extract(&fixture.dump);
    let expects_flat = fixture
        .expect
        .iter()
        .any(|(k, v)| k == "kind" && v == "flat");
    let expects_none = fixture
        .expect
        .iter()
        .any(|(k, v)| k == "kind" && v == "none");
    if expects_none {
        assert!(extracted.is_none(), "{name}: expected nothing readable");
        return;
    }
    let out = extracted.unwrap_or_else(|| panic!("{name}: nothing extracted"));
    let rendered = out.text.as_str();
    let facts = out.facts.as_ref();
    if expects_flat {
        assert!(
            out.facts.is_none(),
            "{name}: expected flat text, got a thread"
        );
    }
    for (key, value) in &fixture.expect {
        check_expectation(name, key, value, rendered, facts);
    }
    check_invariants(name, &out);
}
/// One `# key: value` expectation against the rendering and its facts.
fn check_expectation(
    name: &str,
    key: &str,
    value: &str,
    rendered: &str,
    facts: Option<&ThreadFacts>,
) {
    let fail = |what: &str| -> ! {
        panic!("{name}: {key}: {value} -- {what}\n--- rendered ---\n{rendered}\n---")
    };
    let need = || facts.unwrap_or_else(|| panic!("{name}: {key} needs a thread\n{rendered}"));
    match key {
        "kind" => {}
        "target.index" => {
            let t = &need().target;
            if format!("{}/{}", t.index, need().total_messages) != *value {
                fail(&format!("got {}/{}", t.index, need().total_messages));
            }
        }
        "target.sender" => {
            if need().target.sender_name.as_deref() != Some(value) {
                fail(&format!("got {:?}", need().target.sender_name));
            }
        }
        "target.email" => {
            if need().target.sender_email.as_deref() != Some(value) {
                fail(&format!("got {:?}", need().target.sender_email));
            }
        }
        "target.sent" => {
            if need().target.sent.as_deref() != Some(value) {
                fail(&format!("got {:?}", need().target.sent));
            }
        }
        "target.from_user" => {
            if need().target.from_user.to_string() != *value {
                fail("from_user mismatch");
            }
        }
        "target.collapsed" => {
            if need().target.collapsed.to_string() != *value {
                fail("collapsed mismatch");
            }
        }
        "target.body_contains" => {
            if !need().target.body.contains(value) {
                fail("target body lacks text");
            }
        }
        "target.body_excludes" => {
            if need().target.body.contains(value) {
                fail("target body has excluded text");
            }
        }
        "basis" => {
            let got = match need().basis {
                TargetBasis::FocusedMessage => "focused",
                TargetBasis::ReplyBox => "reply_box",
                TargetBasis::LatestMessage => "latest",
            };
            if got != value {
                fail(&format!("got {got}"));
            }
        }
        "user" => {
            if need().user.as_deref() != Some(value) {
                fail(&format!("got {:?}", need().user));
            }
        }
        "subject" => {
            if need().subject.as_deref() != Some(value) {
                fail(&format!("got {:?}", need().subject));
            }
        }
        "participant" => {
            let hit = need()
                .participants
                .iter()
                .any(|p| p.name.as_deref() == Some(value) || p.email.as_deref() == Some(value));
            if !hit {
                fail("participant missing");
            }
        }
        "participant_absent" => {
            let hit = need()
                .participants
                .iter()
                .any(|p| p.name.as_deref() == Some(value) || p.email.as_deref() == Some(value));
            if hit {
                fail("participant present");
            }
        }
        "complete" => {
            if need().complete.to_string() != *value {
                fail("complete mismatch");
            }
        }
        "omitted" => {
            if need().omitted_messages.to_string() != *value {
                fail(&format!("got {}", need().omitted_messages));
            }
        }
        "excerpt_has" => {
            let hit = need().excerpt.iter().any(|m| m.index.to_string() == *value);
            if !hit {
                fail("excerpt lacks message");
            }
        }
        "excerpt_lacks" => {
            let hit = need().excerpt.iter().any(|m| m.index.to_string() == *value);
            if hit {
                fail("excerpt has message");
            }
        }
        "rendered_contains" => {
            if !rendered.contains(value) {
                fail("rendering lacks text");
            }
        }
        "rendered_excludes" => {
            if rendered.contains(value) {
                fail("rendering has excluded text");
            }
        }
        "rendered_max_bytes" => {
            if rendered.len() > value.parse::<usize>().unwrap() {
                fail(&format!("rendering is {} bytes", rendered.len()));
            }
        }
        other => panic!("{name}: unknown expectation {other}"),
    }
}
/// Invariants for every fixture: bounded, and no message line is ever mistaken for a header.
fn check_invariants(name: &str, out: &Rendered) {
    assert!(
        out.text.len() <= MAX_RENDER_BYTES + 1024,
        "{name}: unbounded rendering"
    );
    if out.facts.is_some() {
        for line in out.text.lines() {
            let header = line.starts_with("--- Message ");
            let body = line.starts_with(BODY_PREFIX);
            let known = line.starts_with("Email thread (")
                || line.starts_with("Subject: ")
                || line.starts_with("You (the person replying): ")
                || line.starts_with("Participants: ")
                || line.starts_with('(');
            assert!(header || body || known, "{name}: stray line {line:?}");
        }
        let targets = out
            .text
            .lines()
            .filter(|l| !l.starts_with(BODY_PREFIX) && l.contains("[REPLY TARGET"))
            .count();
        let marked = out
            .text
            .lines()
            .filter(|l| l.starts_with("--- Message ") && l.contains("[REPLY TARGET"))
            .count();
        assert_eq!(
            (targets, marked),
            (1, 1),
            "{name}: exactly one reply target"
        );
    }
}
fn fixture_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/threads")
}
#[test]
fn every_synthetic_thread_selects_the_right_reply_target() {
    let mut names: Vec<_> = std::fs::read_dir(fixture_dir())
        .expect("fixture directory")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ax"))
        .collect();
    names.sort();
    assert!(names.len() >= 12, "fixture set shrank: {}", names.len());
    for path in names {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let fixture = parse_fixture(&std::fs::read_to_string(&path).unwrap());
        assert!(!fixture.expect.is_empty(), "{name}: no expectations");
        check(&name, &fixture);
    }
}
#[test]
fn dump_wire_format_round_trips_hostile_text() {
    let mut dump = AxDump {
        app: "com.google.Chrome".into(),
        title: "Tab\tin title".into(),
        url: "https://mail.google.com/mail/u/0/#inbox/abc".into(),
        clipped: true,
        nodes: vec![AxNode {
            depth: 3,
            role: "AXStaticText".into(),
            subrole: String::new(),
            focused: true,
            dom_id: ":1x".into(),
            classes: vec!["a3s".into(), "aiL".into()],
            text: "line one\nline\ttwo \\ end\r".into(),
            label: "Message Body".into(),
        }],
        focus: Some(FocusRecord {
            role: "AXTextArea".into(),
            subrole: String::new(),
            label: "Message\tBody".into(),
            total_chars: Some(42),
            caret: None,
            readable: true,
            before_clipped: true,
            after_clipped: false,
            before: "line one\nline\ttwo \\ end".into(),
            after: String::new(),
        }),
    };
    let again = AxDump::parse(&dump.encode()).expect("parse");
    // Labels are single-spaced on the way in, like every other field the model sees.
    dump.focus.as_mut().unwrap().label = "Message Body".into();
    assert_eq!(again, dump);
    dump.focus.as_mut().unwrap().label = "Message\tBody".into();
    dump.nodes[0].text = "n\tfake\trecord".into();
    assert_eq!(AxDump::parse(&dump.encode()).unwrap().nodes.len(), 1);
    assert!(AxDump::parse("not a dump").is_none());
}
#[test]
fn quoted_history_and_attribution_lines_are_cut_from_bodies() {
    let lines = vec![
        "Sounds good, Thursday works.".to_string(),
        "".to_string(),
        "On Mon, Oct 12, 2026 at 9:14 AM Alex Rivera <alex@example.invalid> wrote:".to_string(),
        "> earlier text".to_string(),
    ];
    let (kept, quoted) = strip_quoted(lines);
    assert!(quoted);
    assert_eq!(kept, vec!["Sounds good, Thursday works."]);
    let (kept, quoted) = strip_quoted(vec!["Line".into(), "> a quoted line".into(), "More".into()]);
    assert!(quoted && kept == vec!["Line", "More"]);
}
#[test]
fn header_shapes_are_strict_enough_for_body_text() {
    assert!(parse_sender("Alex Rivera <alex@example.invalid>").is_some());
    assert!(parse_sender("<alex@example.invalid>").is_some());
    assert!(parse_sender("Please write to alex@example.invalid").is_none());
    assert!(parse_sender("Thanks, alex@example.invalid is right.").is_none());
    assert!(looks_like_time("Oct 12, 9:14 AM (2 days ago)"));
    assert!(looks_like_time("9:14 AM"));
    assert!(looks_like_time("Mon, Oct 12, 2026, 9:14 AM"));
    assert!(!looks_like_time("Tuesday at 3:00 works for me"));
    assert!(!looks_like_time("Oct 12 is when the budget closes"));
    assert!(!looks_like_time(""));
}
#[test]
fn a_sparse_or_empty_window_never_invents_a_thread() {
    let mut dump = AxDump {
        title: "Inbox - sam@example.invalid - Gmail".into(),
        ..AxDump::default()
    };
    assert!(extract(&dump).is_none());
    dump.nodes.push(AxNode {
        depth: 0,
        role: "AXStaticText".into(),
        text: "Compose".into(),
        ..AxNode::default()
    });
    let out = extract(&dump).expect("flat text");
    assert!(out.facts.is_none());
}
/// A thread of many long messages: the newest are kept, the target is the last, and the
/// size budget holds however long the older history is.
#[test]
fn long_threads_keep_the_most_recent_messages_within_budget() {
    let mut text = String::from(
        "# app: com.google.Chrome\n# title: Budget thread - sam@example.invalid - Gmail\n",
    );
    text.push_str("# target.index: 30/30\n# target.sender: Dana Okafor\n");
    text.push_str("# rendered_max_bytes: 7168\n# excerpt_has: 29\n# excerpt_lacks: 1\n");
    text.push_str("# rendered_contains: Final answer from message thirty\n");
    text.push_str("AXWebArea\n");
    for i in 1..=30 {
        let who = if i % 2 == 0 {
            "Dana Okafor"
        } else {
            "Lee Brandt"
        };
        let mail = if i % 2 == 0 {
            "dana@example.invalid"
        } else {
            "lee@example.invalid"
        };
        let filler = "This paragraph repeats budget details that older messages carry. ".repeat(14);
        let tail = if i == 30 {
            "Final answer from message thirty."
        } else {
            "Still discussing."
        };
        text.push_str(&format!(
            "  AXGroup .adn\n    AXStaticText .gD \"{who}\"\n    AXStaticText .go \"<{mail}>\"\n    AXStaticText .g3 \"Oct {i}, 9:00 AM\"\n    AXGroup .a3s\n      AXStaticText \"{filler}\"\n      AXStaticText \"{tail}\"\n"
        ));
    }
    check("generated-long", &parse_fixture(&text));
}
/// A small-context route asks for a small transcript; the target is still the last message
/// and the structured excerpt is dropped rather than sent twice.
#[test]
fn small_routes_get_a_smaller_transcript_that_still_targets_the_latest_message() {
    let mut text = String::from("# app: com.google.Chrome\n# title: Budget thread - sam@example.invalid - Gmail\nAXWebArea\n");
    for i in 1..=12 {
        let who = if i % 2 == 0 {
            "Dana Okafor"
        } else {
            "Lee Brandt"
        };
        let mail = if i % 2 == 0 {
            "dana@example.invalid"
        } else {
            "lee@example.invalid"
        };
        let filler = "Older budget detail that a small model has no room for. ".repeat(10);
        let tail = if i == 12 {
            "Newest ask: approve by Friday."
        } else {
            "Still discussing."
        };
        text.push_str(&format!(
            "  AXGroup .adn\n    AXStaticText .gD \"{who}\"\n    AXStaticText .go \"<{mail}>\"\n    AXStaticText .g3 \"Oct {i}, 9:00 AM\"\n    AXGroup .a3s\n      AXStaticText \"{filler}\"\n      AXStaticText \"{tail}\"\n"
        ));
    }
    let fixture = parse_fixture(&text);
    let small = extract_within(&fixture.dump, 1536).expect("small transcript");
    let full = extract(&fixture.dump).expect("full transcript");
    assert!(small.text.len() <= 1536 + 400, "{} bytes", small.text.len());
    assert!(small.text.len() < full.text.len());
    let facts = small.facts.as_ref().expect("thread");
    assert_eq!((facts.target.index, facts.total_messages), (12, 12));
    assert!(facts.target.body.contains("approve by Friday"));
    assert!(
        facts.excerpt.is_empty(),
        "no duplicate excerpt on a small route"
    );
    assert!(facts.omitted_messages > 0 && small.truncated);
    assert!(full.facts.as_ref().unwrap().excerpt.len() > 1);
}
/// `cargo test show_renderings -- --ignored --nocapture` prints what the model would be given.
#[test]
#[ignore]
fn show_renderings() {
    let mut names: Vec<_> = std::fs::read_dir(fixture_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    names.sort();
    for path in names {
        let fixture = parse_fixture(&std::fs::read_to_string(&path).unwrap());
        println!("=== {}", path.file_name().unwrap().to_string_lossy());
        match extract(&fixture.dump) {
            Some(r) => println!("{}", r.text),
            None => println!("(nothing)"),
        }
    }
}
