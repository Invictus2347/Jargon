//! Domain vocabulary for Prompt intent. A pack is a short, curated list of
//! `lay cue -> term of art (precise meaning)` entries that is appended to the
//! system text so a small model can name what the user described with the term
//! a practitioner would use. A pack never authorizes adding scope: the policy
//! says a term may only name what the user described.
//!
//! Selection is deterministic: keyword scoring on the request (case-insensitive,
//! whole-word) plus a prior from the selected perspective. No match means no
//! lexicon, so a request that is not about a covered field is compiled exactly
//! as before.
//!
//! Sources read while writing the packs:
//! - Interface: Apple HIG sheets, popovers, layout, accessibility (hit target
//!   sizes, Reduce Motion), motion; MDN Popover API, ARIA `status` role,
//!   `:focus-visible`, `box-shadow`, Web Audio visualizations (AnalyserNode);
//!   W3C WCAG 2.2 Target Size (Minimum), WAI-ARIA APG dialog (modal); Nielsen
//!   Norman Group on skeleton screens. "Pill/capsule" as a shape name and
//!   "empty state" are established design usage that no opened page defines.
//! - Motion: Motion docs (motion.dev) transitions, layout animations and
//!   animation props; MDN `prefers-reduced-motion`, `transform-origin`,
//!   easing functions, Web Animations API, `requestAnimationFrame`; Apple HIG
//!   motion (interruptible and cancellable) and accessibility (Reduce Motion).
//!   "Ease-out for enters" is Material Design's decelerate guidance as reported
//!   by secondary sources; m3.material.io did not render for fetching.
//! - Software: MDN glossary (idempotent); CSS-Tricks (debounce, throttle).
//!   Reproduction steps, expected versus actual, regression test, race
//!   condition, refactor, acceptance criteria and retry are textbook
//!   engineering usage; the MDN race-condition and ISTQB glossary pages did not
//!   load, so those are attributed to established usage only.
//! - Product: ProductPlan glossary (user story format). The remaining terms are
//!   established product-management usage, not opened here.
//! - Marketing, Writing: established practitioner usage, not opened here.
use crate::{Level, Perspective};

/// A curated vocabulary pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pack {
    Interface,
    Motion,
    Software,
    Product,
    Marketing,
    Writing,
}

const MAX_PACKS: usize = 2;
/// A pack must score at least this to be selected without a perspective prior.
const MIN_SCORE: u32 = 2;
/// Perspective prior; large enough that an explicit perspective always selects its pack.
const PRIOR: u32 = 3;

const HEADER_FULL: &str = "Domain vocabulary (lay cue -> term of art). Name what the user described by its term, keeping their details; never use a term to add anything:";
const HEADER_COMPACT: &str =
    "Domain vocabulary (cue = term; name what the user described, add nothing):";

// The skeleton entry leads: on the bundled 4B model it was named reliably only
// from first position (12/12 lay phrasings against 9/12 further down), and the
// probe showed no false positives on other loading or interface requests.
const INTERFACE_NAMES: &str = "Interface:
- while content loads, a blank template, empty layout or grey outline (boxes, bars, shapes, shimmer) instead of a spinner -> skeleton screen / skeleton loader
- small floating status display -> HUD / overlay
- rounded pill-shaped bar -> pill (capsule): radius is half the height
- message that appears then fades -> toast (transient, non-blocking)
- box attached to a button or icon -> popover (non-modal)
- small hint on hover -> tooltip (text only, not interactive, on hover/focus)
- list of actions from a button -> menu / dropdown
- panel sliding in from an edge -> sheet / drawer (scoped task over the parent view; detent = resting height)
- box in the middle blocking the page -> modal dialog (blocks the content beneath); dimmed layer behind it -> scrim / backdrop
- no items exist yet (first use or zero results) -> empty state
- look on mouse-over, click, greyed out -> interaction states: hover, focus (web: :focus-visible), pressed (web: :active), disabled
- what the eye sees first -> visual hierarchy (order of attention: size, weight, contrast, grouping)
- breathing room -> spacing (padding inside, margin/gap between)
- looks lifted off the page -> drop shadow (box-shadow)
- moving audio bars -> waveform (amplitude over time) vs level meter (one live level) vs spectrum bars (per-frequency)";

const INTERFACE_CRAFT: &str = "- toast announcement -> web: role=\"status\" (advisory) or role=\"alert\" (urgent)
- too small to click -> hit target (clickable area, may exceed the visual; WCAG 2.2: 24x24 CSS px; HIG: iOS 44x44 pt, macOS 28x28 pt)
- hard to read -> contrast ratio (WCAG 4.5:1 for body text)";

const INTERFACE_COMPACT: &str = "Interface: floating status display = HUD/overlay; rounded bar = pill (capsule); fading message = toast; box on a button = popover; edge panel = sheet/drawer; blocking box = modal dialog; blank/grey layout while loading = skeleton screen; mouse-over/click/greyed = hover/pressed/disabled; eye order = visual hierarchy; small tap area = hit target; audio bars = waveform vs level meter vs spectrum bars.";

const MOTION_NAMES: &str = "Motion:
- appears or disappears -> enter / exit transition (Motion: initial -> animate on mount; exit needs the element kept mounted)
- natural bouncy movement -> spring: physics-based (stiffness, damping, mass) or duration-based (duration, bounce; bounce 0 = no overshoot)
- speed curve, smooth start and stop -> easing curve: ease-out (starts fast, ends slow) for enters, ease-in for exits, linear is constant, cubic-bezier is custom
- how long it takes -> duration
- grows out of its source -> scale from the anchor via transform-origin
- one after another -> stagger (per-child delay offset); parent timing children is orchestration
- goes up then down -> keyframes (values passed through in order)
- smoothly rearranges when the layout changes -> layout animation (size and position animate via transform)
- one thing turns into another -> shared-element transition (Motion: matching layoutId); same element changes shape -> morph / crossfade
- reacts to hover or press -> gesture animation (Motion: whileHover, whileTap)
- animates when scrolled into view -> scroll-triggered (Motion: whileInView)";

const MOTION_CRAFT: &str = "- can be stopped or redirected midway -> interruptible animation (cancellable without waiting for it to finish)
- press feedback -> slight scale-down on whileTap
- smooth, not janky -> animate transform and opacity only
- for people sensitive to motion -> reduced-motion fallback: honor prefers-reduced-motion: reduce (Apple Reduce Motion: replace x/y/z moves with fades, tighten springs)
- smooth live meter or wave -> requestAnimationFrame loop (drive progress from its timestamp, not a fixed step)";

const MOTION_COMPACT: &str = "Motion: shows/hides = enter/exit transition; bouncy = spring; speed curve = easing (ease-out for enters, ease-in for exits); grows from source = scale from transform-origin; one after another = stagger; rearranges = layout animation; turns into = shared-element transition; hover/press = whileHover/whileTap; scrolled into view = whileInView.";

const SOFTWARE_NAMES: &str = "Software:
- steps to make it happen -> reproduction steps (minimal, numbered), with expected vs actual behavior
- worked before, broke now -> regression (a regression test pins the previously working behavior)
- works sometimes, fails sometimes -> intermittent (flaky) failure; cause unknown until reproduced
- user's guess about the cause -> hypothesis (keep it marked as the user's guess)
- two things stepping on each other -> race condition (result depends on the timing or order of concurrent operations)
- safe to run twice -> idempotent (repeating the operation has the same effect as doing it once)
- many rapid calls become one after things go quiet -> debounce; at most once per interval -> throttle
- clean up without changing what it does -> refactor without behavior change
- done when -> acceptance criteria (testable conditions)
- crash with a message -> stack trace and exact error message, quoted verbatim
- remember the answer for reuse -> cache
- change the shape of stored data -> schema migration";

const SOFTWARE_CRAFT: &str =
    "- try again if it fails -> retry policy (state attempts; retry only idempotent operations)
- when a cache goes stale -> cache invalidation";

const SOFTWARE_COMPACT: &str = "Software: steps to make it happen = reproduction steps, expected vs actual; worked before = regression; sometimes fails = intermittent (flaky) failure; user's guess = hypothesis (keep marked); stepping on each other = race condition; safe to repeat = idempotent; rapid calls collapse = debounce, capped rate = throttle; cleanup = refactor without behavior change.";

const PRODUCT_NAMES: &str = "Product:
- what a user wants to do -> user story (\"As a [persona], I want [action] so that [goal]\")
- done when -> acceptance criteria (testable conditions)
- what is in and out -> scope and non-goals
- the document describing the feature -> PRD (product requirements document)
- what to build first -> prioritization; the planned sequence over time is the roadmap
- smallest testable version -> MVP (minimum viable product)
- how we know it worked -> success metric
- who it is for -> target user (persona)
- the list of work waiting -> backlog
- compare two versions -> A/B test (controlled experiment)";

const PRODUCT_CRAFT: &str = "- must not get worse -> guardrail metric";

const PRODUCT_COMPACT: &str = "Product: what a user wants = user story; done when = acceptance criteria; in/out = scope and non-goals; feature document = PRD; smallest testable version = MVP; how we know it worked = success metric; work waiting = backlog; two versions = A/B test.";

const MARKETING_NAMES: &str = "Marketing:
- why it is better for them -> value proposition
- who it is for -> target audience (segment)
- what we want them to do -> call to action (CTA)
- the big line at the top -> headline
- the first line that grabs attention -> hook
- page people land on from an ad -> landing page
- where they are in deciding -> funnel stage (awareness, consideration, conversion)
- share of visitors who sign up -> conversion rate (conversions / visitors)
- share who leave after one page -> bounce rate
- compare two versions -> A/B test (variants)
- how we sound -> brand voice
- where we sit against others -> positioning
- customer quotes and results -> social proof (testimonials, case studies)
- where it runs -> channel (email, paid social, search, organic)";

const MARKETING_CRAFT: &str = "";

const MARKETING_COMPACT: &str = "Marketing: why it is better = value proposition; who it is for = target audience (segment); what we want them to do = call to action (CTA); top line = headline; first attention grab = hook; ad destination = landing page; deciding stage = funnel stage; visitors who sign up = conversion rate; two versions = A/B test; how we sound = brand voice.";

const WRITING_NAMES: &str = "Writing:
- who will read it -> audience
- why it exists -> purpose
- how it sounds -> tone and voice
- the shape of the piece -> structure (outline)
- the first lines that hook -> opening (lede)
- the main claim -> thesis
- how long -> length (word count)
- fix typos only -> proofread; fix grammar and consistency -> copyedit; fix flow and sentences -> line edit; fix structure and argument -> developmental edit
- say it more briefly -> tighten (cut filler and repetition)
- who is speaking -> point of view (first, second or third person)
- level of formality -> register";

const WRITING_CRAFT: &str = "";

const WRITING_COMPACT: &str = "Writing: who reads it = audience; why = purpose; how it sounds = tone and voice; shape = structure (outline); first lines = opening (lede); main claim = thesis; typos only = proofread, grammar = copyedit, flow = line edit, structure = developmental edit; formality = register.";

// One worked example per pack, shown with the pack in both forms. Each is a pure
// rename and tighten of what the user said, so a copy of its shape cannot add
// scope. Invented for these packs; none is drawn from the eval cases.
const INTERFACE_EXAMPLE: &str = "Example (Medium): \"when you tap the profile picture show a small box next to it with the account options\" -> \"Popover anchored to the profile avatar, opened on tap, listing the account options.\"";
const MOTION_EXAMPLE: &str = "Example (Medium): \"make the settings panel slide in from the side with a little bounce at the end\" -> \"Settings drawer: enter transition from the side as a spring with a small bounce.\"";
const SOFTWARE_EXAMPLE: &str = "Example (Medium): \"if two people save at the same time one of the saves gets lost\" -> \"Race condition: when two users save concurrently, one save is lost.\"";
const PRODUCT_EXAMPLE: &str = "Example (Medium): \"as a manager I want to see which tasks are late so I can chase them, only that for the first version\" -> \"User story: As a manager, I want to see overdue tasks so that I can follow up. Scope: the first version (MVP) is this story only.\"";
const MARKETING_EXAMPLE: &str = "Example (Medium): \"the big line on the signup page should say it's free and quick and the button should say start now\" -> \"Signup page: headline says it is free and quick; CTA button reads 'Start now'.\"";
const WRITING_EXAMPLE: &str = "Example (Medium): \"check this paragraph for typos and grammar but don't change what it says\" -> \"Copyedit this paragraph for typos and grammar; do not change its content.\"";

/// Appended once after the last worked example.
pub(crate) const NEVER_ADD: &str = "Leave values the user did not give unspecified; never ask about them. Rewrite rather than ask unless the task itself is ambiguous.";
const CRAFT_HEADER: &str = "Craft defaults (High only, label as suggestions):";

impl Pack {
    /// The worked example emitted with the pack, outside the pack's own budget.
    pub(crate) fn example(self) -> &'static str {
        match self {
            Pack::Interface => INTERFACE_EXAMPLE,
            Pack::Motion => MOTION_EXAMPLE,
            Pack::Software => SOFTWARE_EXAMPLE,
            Pack::Product => PRODUCT_EXAMPLE,
            Pack::Marketing => MARKETING_EXAMPLE,
            Pack::Writing => WRITING_EXAMPLE,
        }
    }

    fn names(self) -> &'static str {
        match self {
            Pack::Interface => INTERFACE_NAMES,
            Pack::Motion => MOTION_NAMES,
            Pack::Software => SOFTWARE_NAMES,
            Pack::Product => PRODUCT_NAMES,
            Pack::Marketing => MARKETING_NAMES,
            Pack::Writing => WRITING_NAMES,
        }
    }

    fn craft(self) -> &'static str {
        match self {
            Pack::Interface => INTERFACE_CRAFT,
            Pack::Motion => MOTION_CRAFT,
            Pack::Software => SOFTWARE_CRAFT,
            Pack::Product => PRODUCT_CRAFT,
            Pack::Marketing => MARKETING_CRAFT,
            Pack::Writing => WRITING_CRAFT,
        }
    }

    fn compact(self) -> &'static str {
        match self {
            Pack::Interface => INTERFACE_COMPACT,
            Pack::Motion => MOTION_COMPACT,
            Pack::Software => SOFTWARE_COMPACT,
            Pack::Product => PRODUCT_COMPACT,
            Pack::Marketing => MARKETING_COMPACT,
            Pack::Writing => WRITING_COMPACT,
        }
    }

    fn keywords(self) -> &'static [(&'static str, u32)] {
        match self {
            Pack::Interface => INTERFACE_KEYS,
            Pack::Motion => MOTION_KEYS,
            Pack::Software => SOFTWARE_KEYS,
            Pack::Product => PRODUCT_KEYS,
            Pack::Marketing => MARKETING_KEYS,
            Pack::Writing => WRITING_KEYS,
        }
    }
}

// Keywords: whitespace-separated words form a phrase that must match
// consecutive words. A trailing `*` matches any word with that prefix. The
// weight is 2 for a cue that is clear on its own and 1 for one that is only
// suggestive; a pack needs a total of 2 to be selected on keywords alone.
const INTERFACE_KEYS: &[(&str, u32)] = &[
    ("ui", 2),
    ("ux", 2),
    ("user interface", 2),
    ("button*", 2),
    ("modal*", 2),
    ("toast*", 2),
    ("popover*", 2),
    ("popup*", 2),
    ("pop up", 2),
    ("pill", 2),
    ("pills", 2),
    ("capsule*", 2),
    ("tooltip*", 2),
    ("dropdown*", 2),
    ("sidebar*", 2),
    ("navbar*", 2),
    ("nav bar", 2),
    ("menu bar", 2),
    ("menubar", 2),
    ("hud", 2),
    ("overlay*", 2),
    ("sheet*", 2),
    ("drawer*", 2),
    ("dialog", 2),
    ("dialogs", 2),
    ("hover*", 2),
    ("empty state*", 2),
    ("skeleton*", 2),
    ("spinner*", 2),
    ("spinny", 2),
    ("spinn*", 1),
    ("loader*", 2),
    ("loading screen*", 2),
    ("loading state*", 2),
    ("loading indicator*", 2),
    ("load*", 1),
    ("placeholder*", 2),
    ("shimmer*", 2),
    ("grey box*", 2),
    ("gray box*", 2),
    ("blank", 1),
    ("outline*", 1),
    ("template*", 1),
    ("message*", 1),
    ("fade*", 1),
    ("click*", 1),
    ("tap*", 1),
    ("box", 1),
    ("boxes", 1),
    ("waveform*", 2),
    ("audio wave*", 2),
    ("sound wave*", 2),
    ("level meter*", 2),
    ("visualizer*", 2),
    ("equalizer*", 2),
    ("padding", 2),
    ("typography", 2),
    ("font*", 2),
    ("shadow*", 2),
    ("wireframe*", 2),
    ("mockup*", 2),
    ("dark mode", 2),
    ("responsive", 1),
    ("checkbox*", 2),
    ("toggle*", 2),
    ("badge*", 1),
    ("dashboard*", 1),
    ("logo*", 1),
    ("icon*", 1),
    ("card*", 1),
    ("screen*", 1),
    ("layout*", 1),
    ("page", 1),
    ("bar", 1),
    ("menu*", 1),
    ("tab", 1),
    ("tabs", 1),
    ("slider*", 1),
    ("banner*", 1),
    ("header*", 1),
    ("footer*", 1),
    ("rounded", 1),
    ("border*", 1),
    ("margin*", 1),
    ("spacing", 1),
    ("color*", 1),
    ("colour*", 1),
    ("design*", 1),
    ("widget*", 1),
    ("component*", 1),
    ("alignment", 1),
    ("align*", 1),
];

const MOTION_KEYS: &[(&str, u32)] = &[
    ("animat*", 2),
    ("transition*", 1),
    ("spring*", 1),
    ("easing", 2),
    ("ease", 1),
    ("bounc*", 1),
    ("one after another", 2),
    ("slide* in", 2),
    ("sliding in", 2),
    ("click*", 1),
    ("press*", 1),
    ("tap*", 1),
    ("feel*", 1),
    ("fade*", 2),
    ("fading", 2),
    ("slide*", 1),
    ("sliding", 2),
    ("pop", 2),
    ("pops", 2),
    ("popping", 2),
    ("pop up", 2),
    ("stagger*", 2),
    ("morph*", 2),
    ("motion", 2),
    ("wiggle*", 2),
    ("swoosh*", 2),
    ("zoom*", 1),
    ("keyframe*", 2),
    ("appear*", 1),
    ("disappear*", 1),
    ("dismiss*", 1),
    ("smooth*", 1),
    ("snappy", 1),
    ("reveal*", 1),
    ("grow*", 1),
    ("shrink*", 1),
    ("expand*", 1),
    ("collapse*", 1),
];

const SOFTWARE_KEYS: &[(&str, u32)] = &[
    ("bug*", 2),
    ("crash*", 2),
    ("stack trace*", 2),
    ("exception*", 2),
    ("regression*", 2),
    ("refactor*", 2),
    ("unit test*", 2),
    ("race condition*", 2),
    ("deadlock*", 2),
    ("memory leak*", 2),
    ("debounce*", 2),
    ("throttl*", 2),
    ("idempoten*", 2),
    ("async*", 2),
    ("api", 2),
    ("apis", 2),
    ("endpoint*", 2),
    ("database*", 2),
    ("sql", 2),
    ("typescript", 2),
    ("javascript", 2),
    ("python", 2),
    ("rust", 2),
    ("swift", 1),
    ("react", 1),
    ("repo", 2),
    ("repository", 2),
    ("pull request*", 2),
    ("merge conflict*", 2),
    ("compile*", 2),
    ("compiler*", 2),
    ("lint*", 2),
    ("backend", 2),
    ("frontend", 2),
    ("segfault*", 2),
    ("flaky", 2),
    ("repro", 2),
    ("reproduc*", 2),
    ("migration*", 2),
    ("schema*", 2),
    ("error*", 1),
    ("intermittent*", 2),
    ("sometimes", 1),
    ("test*", 1),
    ("function*", 1),
    ("deploy*", 1),
    ("commit*", 1),
    ("build*", 1),
    ("cache*", 1),
    ("retry", 1),
    ("retries", 1),
    ("timeout*", 1),
    ("latency", 1),
    ("class", 1),
    ("classes", 1),
    ("method", 1),
    ("methods", 1),
    ("code", 1),
];

const PRODUCT_KEYS: &[(&str, u32)] = &[
    ("user story", 2),
    ("user stories", 2),
    ("prd", 2),
    ("acceptance criteria", 2),
    ("roadmap*", 2),
    ("backlog*", 2),
    ("mvp", 2),
    ("product requirements", 2),
    ("feature request*", 2),
    ("prioriti*", 2),
    ("okr*", 2),
    ("kpi*", 2),
    ("north star", 2),
    ("user research", 2),
    ("persona*", 2),
    ("job to be done", 2),
    ("jobs to be done", 2),
    ("jtbd", 2),
    ("sprint*", 2),
    ("stakeholder*", 2),
    ("success metric*", 2),
    ("feature*", 1),
    ("requirement*", 1),
    ("metric*", 1),
    ("customer*", 1),
    ("scope", 1),
    ("release*", 1),
    ("launch*", 1),
    ("spec", 1),
];

const MARKETING_KEYS: &[(&str, u32)] = &[
    ("landing page*", 2),
    ("ad copy", 2),
    ("ads", 2),
    ("campaign*", 2),
    ("call to action", 2),
    ("cta", 2),
    ("headline*", 2),
    ("value proposition*", 2),
    ("a b test*", 2),
    ("funnel*", 2),
    ("conversion*", 2),
    ("subject line*", 2),
    ("seo", 2),
    ("tweet*", 2),
    ("bounce rate", 2),
    ("post", 1),
    ("thread", 1),
    ("announce*", 1),
    ("launch*", 1),
    ("social post*", 2),
    ("tagline*", 2),
    ("slogan*", 2),
    ("brand voice", 2),
    ("target audience", 2),
    ("lead gen*", 2),
    ("positioning", 2),
    ("copywrit*", 2),
    ("newsletter*", 1),
    ("ad", 1),
    ("audience*", 1),
    ("brand*", 1),
    ("promo*", 1),
    ("marketing", 1),
    ("testimonial*", 1),
];

const WRITING_KEYS: &[(&str, u32)] = &[
    ("essay*", 2),
    ("article*", 2),
    ("blog post*", 2),
    ("blog", 2),
    ("newsletter*", 2),
    ("speech*", 1),
    ("short story", 2),
    ("poem*", 2),
    ("screenplay*", 2),
    ("cover letter*", 2),
    ("proofread*", 2),
    ("copyedit*", 2),
    ("paragraph*", 2),
    ("thesis statement*", 2),
    ("op ed", 2),
    ("memoir*", 2),
    ("eulogy", 2),
    ("narrative*", 1),
    ("rewrite*", 1),
    ("tone", 1),
    ("voice", 1),
    ("draft*", 1),
    ("email*", 1),
    ("letter*", 1),
    ("edit*", 1),
    ("wording", 1),
];

const ALL: [Pack; 6] = [
    Pack::Interface,
    Pack::Motion,
    Pack::Software,
    Pack::Product,
    Pack::Marketing,
    Pack::Writing,
];

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn word_matches(pattern: &str, word: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => word.starts_with(prefix),
        None => pattern == word,
    }
}

fn phrase_matches(phrase: &str, words: &[String]) -> bool {
    let parts: Vec<&str> = phrase.split(' ').collect();
    words.len() >= parts.len()
        && words.windows(parts.len()).any(|window| {
            parts
                .iter()
                .zip(window)
                .all(|(pattern, word)| word_matches(pattern, word))
        })
}

fn keyword_score(pack: Pack, words: &[String]) -> u32 {
    pack.keywords()
        .iter()
        .filter(|(phrase, _)| phrase_matches(phrase, words))
        .map(|(_, weight)| weight)
        .sum()
}

/// The perspective's own pack, which an explicit perspective always selects.
fn prior(perspective: Perspective) -> Option<Pack> {
    match perspective {
        Perspective::WebDesigner => Some(Pack::Interface),
        Perspective::SoftwareEngineer => Some(Pack::Software),
        Perspective::ProductManager => Some(Pack::Product),
        Perspective::Marketer => Some(Pack::Marketing),
        Perspective::Writer => Some(Pack::Writing),
        _ => None,
    }
}

/// Up to two packs for a request, best first. Auto and Founder use keywords
/// only. A perspective that belongs to a field without a pack (Physician,
/// Lawyer, Researcher) or a user-written Custom role gets none, so another
/// field's vocabulary is never pushed into it.
pub fn select_packs(request: &str, perspective: Perspective) -> Vec<Pack> {
    if matches!(
        perspective,
        Perspective::Physician
            | Perspective::Lawyer
            | Perspective::Researcher
            | Perspective::Custom
    ) {
        return Vec::new();
    }
    let words = words(request);
    let prior_pack = prior(perspective);
    let mut scored: Vec<(Pack, u32)> = ALL
        .iter()
        .map(|&pack| {
            let keyword = keyword_score(pack, &words);
            let bonus = if prior_pack == Some(pack) { PRIOR } else { 0 };
            (pack, keyword + bonus)
        })
        .filter(|&(_, score)| score >= MIN_SCORE)
        .collect();
    // Highest score first; equal scores keep the declaration order of `Pack`.
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().take(MAX_PACKS).map(|(p, _)| p).collect()
}

/// The vocabulary block for the selected packs, or `None` when none apply.
/// Low and Medium get naming entries only; High adds the craft defaults under
/// their own sub-header. `compact` is the short form for a small-context route
/// and carries naming entries at every level.
pub fn lexicon_text(packs: &[Pack], compact: bool, level: Level) -> Option<String> {
    if packs.is_empty() {
        return None;
    }
    let mut out = String::from(if compact { HEADER_COMPACT } else { HEADER_FULL });
    for pack in packs {
        out.push('\n');
        if compact {
            out.push_str(pack.compact());
        } else {
            out.push_str(pack.names());
            if level == Level::High && !pack.craft().is_empty() {
                out.push('\n');
                out.push_str(CRAFT_HEADER);
                out.push('\n');
                out.push_str(pack.craft());
            }
        }
        out.push('\n');
        out.push_str(pack.example());
    }
    out.push('\n');
    out.push_str(NEVER_ADD);
    Some(out)
}
