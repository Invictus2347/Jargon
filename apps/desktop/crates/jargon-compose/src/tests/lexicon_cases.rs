//! Domain vocabulary: deterministic pack selection, size budgets, and wiring that touches
//! Prompt intent only.
use super::*;
use crate::lexicon::NEVER_ADD;

const EXAMPLE: &str =
    "make an animation for the dictation so a pill pops up with our logo and an audio wave";
const ALL_PACKS: [Pack; 14] = [
    Pack::Interface,
    Pack::Motion,
    Pack::Software,
    Pack::Product,
    Pack::Marketing,
    Pack::Writing,
    Pack::Game,
    Pack::Systems,
    Pack::Agents,
    Pack::Social,
    Pack::Data,
    Pack::Ops,
    Pack::Visual,
    Pack::Security,
];

fn compiled_system(text: &str, perspective: Perspective, intent: Intent, context: u32) -> String {
    compiled_system_with_output(text, perspective, intent, context, 2048)
}

fn compiled_system_with_output(
    text: &str,
    perspective: Perspective,
    intent: Intent,
    context: u32,
    output: u32,
) -> String {
    let mut request = input();
    request.request.text = text.into();
    request.request.intent = intent;
    request.controls.perspective = perspective;
    request.connection.context_tokens = context;
    request.connection.output_tokens = output;
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let Compilation::Prepared(compiled) =
        compile(request, &identity, &policy, &ByteBudget).unwrap()
    else {
        panic!("expected model request")
    };
    compiled.policy().to_string()
}

#[test]
fn pill_and_waveform_example_selects_interface_then_motion() {
    assert_eq!(
        select_packs(EXAMPLE, Perspective::Auto),
        vec![Pack::Interface, Pack::Motion]
    );
    // A designer perspective always includes Interface, with Motion when the cues are there.
    let designer = select_packs("animate a fade and spring bounce", Perspective::WebDesigner);
    assert_eq!(designer.len(), 2);
    assert!(designer.contains(&Pack::Interface) && designer.contains(&Pack::Motion));
}

#[test]
fn selection_is_case_insensitive_whole_word_and_deterministic() {
    assert_eq!(
        select_packs(
            "THERE IS A BUG, a CRASH and a Stack Trace",
            Perspective::Auto
        ),
        vec![Pack::Software]
    );
    // Substrings of other words do not match: "pillar", "debug" is a bug prefix only by design.
    assert!(select_packs("the pillar of the company", Perspective::Auto).is_empty());
    assert!(select_packs("Keep the bottom bar visible.", Perspective::Auto).is_empty());
    let first = select_packs(EXAMPLE, Perspective::Auto);
    assert_eq!(first, select_packs(EXAMPLE, Perspective::Auto));
}

#[test]
fn bug_report_selects_software_and_a_lone_email_selects_nothing() {
    let bug = "The app crashes when I save twice quickly, it throws an exception. Steps to reproduce below.";
    assert_eq!(select_packs(bug, Perspective::Auto)[0], Pack::Software);
    assert!(select_packs("write me an email", Perspective::Auto).is_empty());
    assert_eq!(
        select_packs("write a blog post about our launch", Perspective::Auto)[0],
        Pack::Writing
    );
    assert!(select_packs("hello", Perspective::Auto).is_empty());
    assert!(select_packs("", Perspective::Auto).is_empty());
}

#[test]
fn an_already_technical_prompt_still_selects_its_pack() {
    let technical = "Add a spring transition with stiffness 300 and damping 20 to the toast.";
    let packs = select_packs(technical, Perspective::Auto);
    assert!(packs.contains(&Pack::Motion));
    assert!(packs.len() <= 2);
}

#[test]
fn perspective_prior_selects_its_pack_and_other_fields_get_none() {
    for (perspective, pack) in [
        (Perspective::WebDesigner, Pack::Interface),
        (Perspective::SoftwareEngineer, Pack::Software),
        (Perspective::ProductManager, Pack::Product),
        (Perspective::Marketer, Pack::Marketing),
        (Perspective::Writer, Pack::Writing),
        (Perspective::GameDeveloper, Pack::Game),
        (Perspective::AgenticEngineer, Pack::Agents),
        (Perspective::SocialMediaCreator, Pack::Social),
        (Perspective::DataAnalyst, Pack::Data),
        (Perspective::DevopsEngineer, Pack::Ops),
        (Perspective::AiVisualCreator, Pack::Visual),
        (Perspective::SecurityEngineer, Pack::Security),
    ] {
        assert_eq!(
            select_packs("hello", perspective),
            vec![pack],
            "{perspective:?}"
        );
    }
    for perspective in [
        Perspective::Physician,
        Perspective::Lawyer,
        Perspective::Researcher,
        Perspective::Custom,
    ] {
        assert!(
            select_packs(EXAMPLE, perspective).is_empty(),
            "{perspective:?}"
        );
    }
    assert!(select_packs("hello", Perspective::Founder).is_empty());
    assert!(
        select_packs("plan the roadmap and backlog", Perspective::Founder).contains(&Pack::Product)
    );
}

#[test]
fn never_more_than_two_packs() {
    let all = "animation toast bug crash roadmap backlog headline campaign essay blog";
    assert_eq!(select_packs(all, Perspective::Auto).len(), 2);
}

#[test]
fn pack_sizes_stay_inside_the_token_budgets() {
    for pack in ALL_PACKS {
        // Each form is measured at its largest level, High.
        let full = lexicon_text(&[pack], false, Level::High).unwrap();
        let compact = lexicon_text(&[pack], true, Level::High).unwrap();
        assert!(full.starts_with("Domain vocabulary"), "{pack:?}");
        assert!(compact.starts_with("Domain vocabulary"), "{pack:?}");
        // The worked example and the fixed line have their own budgets, outside the pack's.
        let example = pack.example();
        let tail = format!("{example}\n{NEVER_ADD}");
        assert!(
            full.ends_with(&tail) && compact.ends_with(&tail),
            "{pack:?}"
        );
        assert!(example.starts_with("Example (Medium): \""), "{pack:?}");
        assert!(
            example.chars().count() <= 260,
            "{pack:?} example is {}",
            example.chars().count()
        );
        assert!(NEVER_ADD.chars().count() <= 160);
        assert_eq!(
            NEVER_ADD,
            "Leave values the user did not give unspecified; never ask about them. Rewrite rather than ask unless the task itself is ambiguous."
        );
        // About 4 characters per token: 450 tokens full, 120 tokens compact.
        let full_len = full.len() - tail.len() - 1;
        let compact_len = compact.len() - tail.len() - 1;
        assert!(full_len <= 1800, "{pack:?} full is {full_len}");
        assert!(compact_len <= 480, "{pack:?} compact is {compact_len}");
        assert!(compact.len() < full.len());
    }
    for level in [Level::Low, Level::Medium, Level::High] {
        assert!(lexicon_text(&[], false, level).is_none());
        assert!(lexicon_text(&[], true, level).is_none());
    }
    let two = lexicon_text(&[Pack::Interface, Pack::Motion], false, Level::Medium).unwrap();
    assert!(two.matches("Domain vocabulary").count() == 1);
    assert!(two.matches(NEVER_ADD).count() == 1);
}

#[test]
fn craft_entries_appear_only_at_high_under_their_own_header() {
    const HEADER: &str = "Craft defaults (High only, label as suggestions):";
    for pack in ALL_PACKS {
        for level in [Level::Low, Level::Medium] {
            let text = lexicon_text(&[pack], false, level).unwrap();
            assert!(!text.contains(HEADER), "{pack:?} {level:?}");
        }
        // Low and Medium are identical, and naming-only.
        assert_eq!(
            lexicon_text(&[pack], false, Level::Low),
            lexicon_text(&[pack], false, Level::Medium)
        );
        // Compact forms carry naming only at every level.
        assert_eq!(
            lexicon_text(&[pack], true, Level::Low),
            lexicon_text(&[pack], true, Level::High)
        );
        assert!(!lexicon_text(&[pack], true, Level::High)
            .unwrap()
            .contains(HEADER));
    }
    // Packs with craft defaults gain the sub-header and entries at High.
    for (pack, craft) in [
        (Pack::Interface, "WCAG 4.5:1"),
        (Pack::Motion, "reduced-motion fallback"),
        (Pack::Software, "retry policy"),
        (Pack::Product, "guardrail metric"),
        (Pack::Game, "16.7 ms at 60 fps"),
        (Pack::Systems, "chaos engineering"),
        (Pack::Agents, "require approval"),
        (Pack::Social, "hook, payoff, CTA"),
        (Pack::Data, "power analysis"),
        (Pack::Ops, "burn rate"),
        (Pack::Visual, "for artifacts"),
        (Pack::Security, "fails before and passes after"),
    ] {
        let medium = lexicon_text(&[pack], false, Level::Medium).unwrap();
        let high = lexicon_text(&[pack], false, Level::High).unwrap();
        assert!(!medium.contains(craft), "{pack:?}");
        assert!(high.contains(HEADER) && high.contains(craft), "{pack:?}");
    }
    // Naming entries stay free of numbers, durations and accessibility prescriptions.
    let motion = lexicon_text(&[Pack::Motion], false, Level::Medium).unwrap();
    for banned in [
        "interruptible",
        "reduced-motion",
        "requestAnimationFrame",
        "opacity only",
        "scale-down",
    ] {
        assert!(!motion.contains(banned), "{banned}");
    }
    let interface = lexicon_text(&[Pack::Interface], false, Level::Medium).unwrap();
    for banned in ["24x24", "44x44", "4.5:1", "role=\"status\""] {
        assert!(!interface.contains(banned), "{banned}");
    }
}

#[test]
fn every_entry_has_a_lay_cue_and_a_term() {
    for pack in ALL_PACKS {
        let full = lexicon_text(&[pack], false, Level::High).unwrap();
        for line in full.lines().filter(|l| l.starts_with("- ")) {
            let (cue, term) = line[2..].split_once(" -> ").expect(line);
            assert!(!cue.trim().is_empty() && !term.trim().is_empty(), "{line}");
        }
    }
}

#[test]
fn lexicon_reaches_prompt_system_text_after_the_brief_and_only_for_prompt_intent() {
    let system = compiled_system(EXAMPLE, Perspective::Auto, Intent::Prompt, 8192);
    let brief = builtin_role_brief(Perspective::Auto).unwrap();
    let at = system
        .find("Domain vocabulary (lay cue")
        .expect("lexicon present");
    assert!(system.find(brief).unwrap() + brief.len() < at);
    assert!(system.contains("Interface:") && system.contains("Motion:"));
    assert!(system.contains("spring: physics-based"));

    // Non-Prompt intents are the bare policy, byte for byte.
    let fluent = compiled_system(EXAMPLE, Perspective::Auto, Intent::FluentWriting, 8192);
    assert_eq!(fluent, POLICY);

    // A request with no cues compiles exactly as before.
    let plain = compiled_system(
        "Keep the bottom bar visible.",
        Perspective::Auto,
        Intent::Prompt,
        8192,
    );
    assert!(plain.ends_with(builtin_role_brief(Perspective::Auto).unwrap()));
    assert!(!plain.contains("Domain vocabulary (lay cue"));
}

#[test]
fn a_typical_request_fits_the_bundled_8192_budget_with_two_packs() {
    for compact in [false, true] {
        let text = lexicon_text(&[Pack::Interface, Pack::Motion], compact, Level::High).unwrap();
        // Two packs stay inside twice the per-pack budgets (about 4 bytes per token).
        assert!(
            text.len()
                <= if compact {
                    2 * 480 + 2 * 260
                } else {
                    2 * 1800 + 2 * 260
                },
            "{}",
            text.len()
        );
    }
    let system = compiled_system(EXAMPLE, Perspective::Auto, Intent::Prompt, 8192);
    assert!(
        system.contains("Domain vocabulary (lay cue -> term of art)"),
        "full form fits 8192"
    );
}

#[test]
fn small_context_routes_use_the_compact_lexicon_with_the_compact_brief() {
    let system =
        compiled_system_with_output(EXAMPLE, Perspective::Auto, Intent::Prompt, 5000, 1024);
    assert!(system.contains("Compact role brief"));
    assert!(system.contains("Domain vocabulary (cue = term"));
    assert!(!system.contains("- small floating status display"));
}

#[test]
fn colloquial_requests_reach_the_right_packs() {
    assert_eq!(
        select_packs(
            "the list should slide in one after another",
            Perspective::Auto
        ),
        vec![Pack::Motion]
    );
    assert_eq!(
        select_packs(
            "make the button feel nicer when you click it",
            Perspective::Auto
        ),
        vec![Pack::Interface, Pack::Motion]
    );
    assert_eq!(
        select_packs("write a launch tweet", Perspective::Auto),
        vec![Pack::Marketing]
    );
    assert_eq!(
        select_packs("fix the bug where login fails sometimes", Perspective::Auto),
        vec![Pack::Software]
    );
}

#[test]
fn a_described_loading_skeleton_selects_interface_without_the_word_skeleton() {
    // Lay descriptions of a skeleton screen, none of which names it.
    for text in [
        "the loading screen I want for this app because I don't want the spinny bar. I want it to where it has a template of where the buttons would be and it shows up blank, and then you can see that as it's loading",
        "that thing where the page shows grey boxes before the content comes in",
        "when the app is loading I want blank shapes where the text and pictures will go instead of the little wheel spinning",
        "make the loading state show a blank template of the layout",
        "I hate the spinning circle when the page loads, can it just show the empty outline of everything",
        "the profile page should show gray bars with a little shimmer until it finishes loading",
        "no spinny wheel, show the empty layout while it loads",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Interface),
            "{text}"
        );
    }
    // A loose word alone is not enough.
    assert!(select_packs("load the truck", Perspective::Auto).is_empty());
    assert!(select_packs("a blank cheque", Perspective::Auto).is_empty());
    assert!(!select_packs("outline the essay", Perspective::Auto).contains(&Pack::Interface));
}

#[test]
fn the_skeleton_entry_carries_lay_cues_and_is_kept_apart_from_empty_state() {
    for compact in [false, true] {
        let text = lexicon_text(&[Pack::Interface], compact, Level::Low).unwrap();
        assert!(text.contains("skeleton screen"), "{compact}");
        assert!(text.contains("blank"), "{compact}");
        let lower = text.to_lowercase();
        assert!(lower.contains("name what the user described"), "{compact}");
        assert!(lower.contains("add"), "{compact}");
    }
    let full = lexicon_text(&[Pack::Interface], false, Level::Low).unwrap();
    let skeleton = full
        .lines()
        .find(|l| l.contains("skeleton screen"))
        .unwrap();
    assert!(skeleton.starts_with("- while content loads"));
    // It leads the pack, where the small bundled model reliably uses it.
    assert_eq!(
        full.lines().skip_while(|l| *l != "Interface:").nth(1),
        Some(skeleton)
    );
    assert!(skeleton.contains("instead of a spinner"));
    let empty = full.lines().find(|l| l.ends_with("empty state")).unwrap();
    assert!(!empty.contains("load"), "{empty}");
}

#[test]
fn low_level_may_name_a_described_thing_but_still_adds_nothing() {
    let system = compiled_system(
        "no spinny wheel, show the empty layout while it loads",
        Perspective::Auto,
        Intent::Prompt,
        8192,
    );
    assert!(POLICY.contains("Low permits surgical corrections, including naming a thing the user described by its term of art."));
    assert!(system.contains("Low: fix wording; where the user describes something that has a term of art, name it by that term"));
    assert!(system.contains("Medium: also rename with terms of art"));
    assert!(system.contains("add no scope"));
    assert!(system.contains("skeleton screen / skeleton loader"));
    // The user's words reach the model only in the payload, never in the system text.
    assert!(!system.contains("spinny wheel"));
}

#[test]
fn toast_and_popover_descriptions_reach_the_interface_pack() {
    assert!(select_packs(
        "when someone saves, show a little message at the bottom that fades away",
        Perspective::Auto
    )
    .contains(&Pack::Interface));
    assert!(select_packs(
        "when you click the share icon show a little box attached to it",
        Perspective::Auto
    )
    .contains(&Pack::Interface));
}

#[test]
fn common_words_in_other_fields_do_not_pull_in_design_packs() {
    let essay = select_packs(
        "transitions between paragraphs in my essay",
        Perspective::Auto,
    );
    assert_eq!(essay, vec![Pack::Writing]);
    let script = select_packs("a screenplay with dialogue", Perspective::Auto);
    assert!(!script.contains(&Pack::Interface), "{script:?}");
    assert!(select_packs("a spring in his step", Perspective::Auto).is_empty());
    assert_eq!(
        select_packs(
            "lower the bounce rate on the landing page",
            Perspective::Auto
        )[0],
        Pack::Marketing
    );
}

#[test]
fn web_only_details_are_tagged_and_scope_creep_is_gone() {
    let interface = lexicon_text(&[Pack::Interface], false, Level::High).unwrap();
    assert!(interface.contains("web: role=\"status\""));
    assert!(interface.contains("web: :focus-visible"));
    assert!(interface.contains("web: :active"));
    assert!(interface.contains("tooltip (text only, not interactive"));
    let motion = lexicon_text(&[Pack::Motion], false, Level::High).unwrap();
    assert!(motion.contains("(Motion: whileHover, whileTap)"));
    assert!(motion.contains("ease-in for exits"));
    let compact = lexicon_text(
        &[Pack::Interface, Pack::Motion, Pack::Product, Pack::Writing],
        true,
        Level::Medium,
    )
    .unwrap();
    assert!(compact.contains("spectrum bars"));
    assert!(compact.contains("smallest testable version = MVP"));
    assert!(compact.contains("flow = line edit"));
    assert!(compact.contains("whileHover/whileTap"));
    let software = lexicon_text(&[Pack::Software], false, Level::High).unwrap();
    assert!(software.contains("retry only idempotent operations"));
    assert!(software.contains("hypothesis (keep it marked as the user's guess)"));
    assert!(!software.contains("backoff"));
}

#[test]
fn worked_examples_are_not_drawn_from_the_eval_cases() {
    // The eval cases are the test set; no example may reuse a five-word run from one.
    let cases =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/jargon/cases.json");
    let Ok(text) = std::fs::read_to_string(cases) else {
        return;
    };
    let cases: serde_json::Value = serde_json::from_str(&text).unwrap();
    let list = cases.get("cases").unwrap_or(&cases).as_array().unwrap();
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    };
    for pack in ALL_PACKS {
        let example = words(pack.example());
        for case in list {
            let input = words(
                case["input"]
                    .as_str()
                    .or(case["text"].as_str())
                    .unwrap_or(""),
            );
            for run in input.windows(5) {
                assert!(
                    !example.windows(5).any(|w| w == run),
                    "{pack:?} example reuses {run:?}"
                );
            }
        }
    }
}

#[test]
fn described_game_feel_selects_the_game_pack() {
    for text in [
        "let the player still jump for a split second after running off a ledge",
        "the hits in my platformer feel weak, add a tiny freeze when the sword connects",
        "in our godot game the physics act different at 30 and 144 fps",
        "make the boss fight telegraph its attacks so players can dodge",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Game),
            "{text}"
        );
    }
    let game = lexicon_text(&[Pack::Game], false, Level::Medium).unwrap();
    for term in [
        "coyote time",
        "input buffering",
        "hitstop",
        "fixed timestep",
    ] {
        assert!(game.contains(term), "{term}");
    }
    // Feel numbers are suggestions, never naming entries.
    assert!(!game.contains("0.1 s") && !game.contains("16.7"));
}

#[test]
fn ordinary_interface_requests_do_not_pull_in_game_vocabulary() {
    for text in [
        "make the button jump a little when you tap it",
        "add a camera icon to the toolbar that opens the photo picker",
        "jump to the settings page when the camera button is pressed",
        "the video player should show a play button and a progress bar",
        "keep the score card visible in the header",
    ] {
        assert!(
            !select_packs(text, Perspective::Auto).contains(&Pack::Game),
            "{text}"
        );
    }
    assert!(select_packs("a game plan for the quarter", Perspective::Auto).is_empty());
}

#[test]
fn described_correctness_problems_select_the_systems_pack() {
    let charge = "if the client retries the payment request the customer gets charged twice";
    assert_eq!(select_packs(charge, Perspective::Auto)[0], Pack::Systems);
    assert!(select_packs(
        "the order service and the inventory service deadlock under load in our microservices",
        Perspective::Auto
    )
    .contains(&Pack::Systems));
    // A software engineer keeps the Software prior and gains Systems from the cues.
    let engineer = select_packs(
        "replicas disagree for a few seconds after a write, is eventual consistency ok here",
        Perspective::SoftwareEngineer,
    );
    assert_eq!(engineer.len(), 2);
    assert!(engineer.contains(&Pack::Software) && engineer.contains(&Pack::Systems));
    assert_eq!(
        select_packs("hello", Perspective::SoftwareEngineer),
        vec![Pack::Software]
    );
    let systems = lexicon_text(&[Pack::Systems], false, Level::Medium).unwrap();
    for term in ["idempotency key", "vacuously true", "backpressure", "authz"] {
        assert!(systems.contains(term), "{term}");
    }
}

#[test]
fn agent_briefs_and_llm_features_select_the_agents_pack() {
    for text in [
        "write a system prompt for our support chatbot that only answers from the docs",
        "tell the coding agent to fix the failing tests and not touch anything else",
        "the llm keeps making up function names, add evals for that",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Agents),
            "{text}"
        );
    }
    // Saying "prompt" alone is not enough; nearly every Prompt request says it.
    assert!(select_packs("make this a better prompt", Perspective::Auto).is_empty());
    let agents = lexicon_text(&[Pack::Agents], false, Level::Medium).unwrap();
    for phrase in [
        "be explicit about done-when",
        "state non-goals",
        "verify before claiming",
        "LLM-as-judge",
    ] {
        assert!(agents.contains(phrase), "{phrase}");
    }
}

#[test]
fn short_form_video_requests_select_the_social_pack() {
    for text in [
        "a tiktok about our coffee shop, grab attention in the first second",
        "write captions and hashtags for this reel",
        "plan a content calendar for my youtube shorts",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Social),
            "{text}"
        );
    }
    let social = lexicon_text(&[Pack::Social], false, Level::Medium).unwrap();
    for term in ["hook", "9:16", "pattern interrupt", "content pillars"] {
        assert!(social.contains(term), "{term}");
    }
    // Generation vocabulary lives in the Visual pack.
    assert!(!social.contains("negative prompt") && !social.contains("golden hour"));
}

#[test]
fn generation_prompts_select_the_visual_pack() {
    for text in [
        "ai video of a woman on a beach at golden hour, camera slowly moving toward her",
        "image generation prompt, cinematic, blurry background, keep out text and watermarks",
        "generate an image of a lighthouse from a low angle with rim light",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Visual),
            "{text}"
        );
    }
    // An image prompt does not drag in agent vocabulary.
    assert!(!select_packs(
        "write a prompt for an ai image of a lighthouse at golden hour",
        Perspective::Auto
    )
    .contains(&Pack::Agents));
    // Ordinary camera and photo interface requests stay out of Visual.
    for text in [
        "add a camera button that opens the photo picker",
        "show the profile picture in a circle next to the name",
        "let users take a photo with the camera and attach it to the message",
    ] {
        assert!(
            !select_packs(text, Perspective::Auto).contains(&Pack::Visual),
            "{text}"
        );
    }
    let visual = lexicon_text(&[Pack::Visual], false, Level::Medium).unwrap();
    for term in [
        "dolly-in",
        "Dutch angle",
        "rule of thirds",
        "negative prompt",
        "character consistency",
        "first frame / last frame",
    ] {
        assert!(visual.contains(term), "{term}");
    }
}

#[test]
fn analysis_requests_select_the_data_pack() {
    for text in [
        "the revenue doubled after I joined orders to customers, is it double counting",
        "is this a b test result statistically significant with this sample size",
        "build a retention curve for each signup cohort",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Data),
            "{text}"
        );
    }
    for text in [
        "add a table with a row for each user and a chart above it",
        "show the data in a dropdown",
        "join the meeting at noon",
    ] {
        assert!(
            !select_packs(text, Perspective::Auto).contains(&Pack::Data),
            "{text}"
        );
    }
    let data = lexicon_text(&[Pack::Data], false, Level::Medium).unwrap();
    for term in ["Simpson's paradox", "join fan-out", "grain of the table"] {
        assert!(data.contains(term), "{term}");
    }
}

#[test]
fn operations_requests_select_the_ops_pack() {
    for text in [
        "write a runbook for when the kubernetes pods keep restarting",
        "set an slo for p99 latency and an error budget policy",
        "roll the new version out as a canary and roll back if errors rise",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Ops),
            "{text}"
        );
    }
    for text in [
        "show an alert dialog when the upload fails",
        "the toast should drift up as it fades",
    ] {
        assert!(
            !select_packs(text, Perspective::Auto).contains(&Pack::Ops),
            "{text}"
        );
    }
    let ops = lexicon_text(&[Pack::Ops], false, Level::Medium).unwrap();
    for term in ["error budget", "blameless postmortem", "toil"] {
        assert!(ops.contains(term), "{term}");
    }
}

#[test]
fn security_requests_select_the_security_pack() {
    for text in [
        "if I change the id in the url I can see other users invoices, threat model this",
        "review this endpoint for sql injection and xss",
    ] {
        assert_eq!(
            select_packs(text, Perspective::Auto).first(),
            Some(&Pack::Security),
            "{text}"
        );
    }
    // Shared engineering cues may rank Software first; Security still comes along.
    assert!(select_packs(
        "our api keys are hardcoded in the repo, plan secret rotation and check for a breach",
        Perspective::Auto
    )
    .contains(&Pack::Security));
    for text in [
        "make the login page look nicer and center the sign in button",
        "add a show password toggle to the login form",
    ] {
        assert!(
            !select_packs(text, Perspective::Auto).contains(&Pack::Security),
            "{text}"
        );
    }
    let security = lexicon_text(&[Pack::Security], false, Level::Medium).unwrap();
    for term in ["IDOR", "SSRF", "least privilege", "responsible disclosure"] {
        assert!(security.contains(term), "{term}");
    }
}

#[test]
fn a_medical_request_still_selects_no_pack() {
    for text in [
        "my patient has a fever and a cough for three days, what tests should I order",
        "summarize the guidelines for managing type 2 diabetes in older adults",
    ] {
        assert!(select_packs(text, Perspective::Auto).is_empty(), "{text}");
    }
    for perspective in [
        Perspective::GameDeveloper,
        Perspective::AgenticEngineer,
        Perspective::SocialMediaCreator,
        Perspective::DataAnalyst,
        Perspective::DevopsEngineer,
        Perspective::AiVisualCreator,
        Perspective::SecurityEngineer,
    ] {
        // The prior only adds the perspective's own pack.
        assert_eq!(
            select_packs(
                "summarize the guidelines for managing diabetes",
                perspective
            )
            .len(),
            1
        );
    }
}
