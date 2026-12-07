//! Cue layer: matcher semantics, ranking, gating, and data checks over the
//! bundled vocabulary files.
use super::*;
use crate::cues::{
    cues_text, fires, parse, select_cues_in, select_from, trigger_matches, Cue, FILES, MAX_CUES,
    MAX_CUES_COMPACT,
};
use crate::lexicon::words;

fn cue(term: &str, when: &[&str], unless: &[&str]) -> Cue {
    Cue {
        term: term.into(),
        means: format!("means {term}"),
        when: when.iter().map(|s| s.to_string()).collect(),
        unless: unless.iter().map(|s| s.to_string()).collect(),
        examples: Vec::new(),
        non_examples: Vec::new(),
        plain: Vec::new(),
    }
}

fn hits(trigger: &str, request: &str) -> bool {
    trigger_matches(trigger, &words(request))
}

#[test]
fn tokens_match_whole_words_in_any_order_case_insensitive() {
    assert!(hits("ledge jump", "Let them JUMP off the ledge"));
    assert!(!hits("ledge jump", "let them jumping off the ledge"));
    assert!(!hits("ledge jump", "the ledges are high"));
    assert!(!hits("", "anything"));
}

#[test]
fn star_is_a_prefix_match() {
    assert!(hits("ledge jump*", "jumping from a ledge"));
    assert!(hits("ledge* jump*", "ledges and jumps"));
    assert!(!hits("ledge jump*", "a leaping ledge"));
}

#[test]
fn tilde_parts_must_be_adjacent_and_in_order() {
    assert!(hits("off~the~edge jump*", "jump right off the edge"));
    assert!(!hits("off~the~edge jump*", "jump off over the edge"));
    assert!(!hits("off~the~edge jump*", "jump the off edge"));
    assert!(hits("fall*~off", "the player falls off"));
    assert!(!hits("fall*~off", "off the player falls"));
}

#[test]
fn unless_suppresses_and_the_best_trigger_is_reported() {
    let c = cue(
        "coyote time",
        &["ledge jump*", "off~the~edge still jump*"],
        &["stock*"],
    );
    assert_eq!(
        fires(&c, &words("run off the edge and still jump")),
        Some(3)
    );
    assert_eq!(fires(&c, &words("jump from the ledge")), Some(2));
    assert_eq!(fires(&c, &words("stock ledge jump")), None);
    assert_eq!(fires(&c, &words("nothing here")), None);
}

#[test]
fn selection_dedupes_by_term_ranks_by_specificity_and_caps() {
    let cues: Vec<(Pack, Cue)> = vec![
        (Pack::Interface, cue("a", &["alpha"], &[])),
        (Pack::Interface, cue("b", &["alpha beta gamma"], &[])),
        (Pack::Game, cue("a", &["alpha beta"], &[])),
        (Pack::Game, cue("c", &["alpha beta"], &[])),
    ];
    let got: Vec<&str> = select_from(&cues, "alpha beta gamma")
        .iter()
        .map(|c| c.term.as_str())
        .collect();
    // "b" (3 tokens) first; the 2-token "a" from Game wins the dedupe over the
    // 1-token Interface "a"; ties keep file order.
    assert_eq!(got, ["b", "a", "c"]);

    let many: Vec<(Pack, Cue)> = (0..10)
        .map(|i| (Pack::Data, cue(&format!("t{i}"), &["word"], &[])))
        .collect();
    let picked = select_from(&many, "word");
    assert_eq!(picked.len(), MAX_CUES);
    assert_eq!(picked[0].term, "t0");
    let full = cues_text(&picked, false).unwrap();
    assert_eq!(full.matches("\n- ").count(), MAX_CUES);
    let compact = cues_text(&picked, true).unwrap();
    assert_eq!(compact.matches(" (means ").count(), MAX_CUES_COMPACT);
    assert!(!compact.contains('\n'));
    assert_eq!(cues_text(&[], false), None);
    assert_eq!(cues_text(&[], true), None);
}

#[test]
fn perspectives_without_packs_get_no_cues() {
    let cues = vec![(Pack::Game, cue("coyote time", &["ledge jump*"], &[]))];
    for p in [
        Perspective::Physician,
        Perspective::Lawyer,
        Perspective::Researcher,
        Perspective::Custom,
    ] {
        assert!(select_cues_in(&cues, "ledge jump", p).is_empty(), "{p:?}");
    }
    for p in [
        Perspective::Auto,
        Perspective::Founder,
        Perspective::GameDeveloper,
    ] {
        assert_eq!(select_cues_in(&cues, "ledge jump", p).len(), 1, "{p:?}");
    }
}

#[test]
fn cues_reach_only_prompt_system_text_after_the_lexicon() {
    let c = cue("coyote time", &["ledge"], &[]);
    let cues = [&c];
    let packs = [Pack::Game];
    let args = |intent, cues: &[&Cue], compact| {
        crate::roles::system_text(
            POLICY,
            intent,
            Perspective::GameDeveloper,
            None,
            &packs,
            cues,
            Level::Medium,
            compact,
        )
    };
    for compact in [false, true] {
        let plain = args(Intent::Prompt, &[], compact).unwrap();
        let with = args(Intent::Prompt, &cues, compact).unwrap();
        let block = cues_text(&cues, compact).unwrap();
        assert_eq!(with, format!("{plain}\n\n{block}"));
        assert!(block.contains("coyote time"));
    }
    assert_eq!(
        args(Intent::FluentWriting, &cues, false),
        args(Intent::FluentWriting, &[], false)
    );
}

#[test]
fn bad_fixture_json_is_a_parse_error() {
    assert!(parse("[]").unwrap().is_empty());
    assert!(parse("{}").is_err());
    assert!(parse(r#"[{"term":"x","means":"y","when":["a"],"examples":[]}]"#).is_err());
    assert!(parse(
        r#"[{"term":"x","means":"y","when":["a"],"examples":[],"non_examples":[],"extra":1}]"#
    )
    .is_err());
    assert!(
        parse(r#"[{"term":"x","means":"y","when":"a","examples":[],"non_examples":[]}]"#).is_err()
    );
    let ok = parse(
        r#"[{"term":"x","means":"y","when":["a b"],"examples":["a b"],"non_examples":["c"]}]"#,
    )
    .unwrap();
    assert!(ok[0].unless.is_empty());
}

#[test]
fn every_vocabulary_file_parses_and_its_cues_are_well_formed() {
    let mut problems = Vec::new();
    for (_, name, json) in FILES {
        let cues = match parse(json) {
            Ok(cues) => cues,
            Err(e) => {
                problems.push(format!("{name}: does not parse: {e}"));
                continue;
            }
        };
        let mut terms = std::collections::HashSet::new();
        for c in &cues {
            let t = &c.term;
            if !terms.insert(t.to_lowercase()) {
                problems.push(format!("{name} / {t}: duplicate term"));
            }
            if c.term.trim().is_empty() || c.when.is_empty() {
                problems.push(format!("{name} / {t}: empty term or no triggers"));
            }
            if c.means.chars().count() >= 120 {
                problems.push(format!("{name} / {t}: means is 120 chars or more"));
            }
            if c.examples.len() < 2 {
                problems.push(format!("{name} / {t}: fewer than 2 examples"));
            }
            if c.non_examples.is_empty() {
                problems.push(format!("{name} / {t}: no non_examples"));
            }
            for e in &c.examples {
                if fires(c, &words(e)).is_none() {
                    problems.push(format!("{name} / {t}: example does not fire: {e:?}"));
                }
            }
            for n in &c.non_examples {
                if fires(c, &words(n)).is_some() {
                    problems.push(format!("{name} / {t}: non_example fires: {n:?}"));
                }
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn bundled_cues_load_once_in_file_order() {
    let all = crate::cues::all();
    assert!(std::ptr::eq(all, crate::cues::all()));
    let order: Vec<Pack> = all.iter().map(|(p, _)| *p).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);
}
