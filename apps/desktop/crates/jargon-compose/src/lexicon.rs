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
//! - Game, Systems, Agents, Social, Data, Ops, Visual, Security: established
//!   practitioner usage (game-feel talks and postmortems, distributed-systems
//!   texts, agent and prompting guides, creator vocabulary, statistics and
//!   analytics-engineering usage, SRE practice, cinematography and
//!   generation-tool vocabulary, OWASP-style application-security usage),
//!   written from that usage and not checked against opened pages. Numbers in their craft entries are
//!   common starting points, labeled as suggestions, not cited figures.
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
    Game,
    Systems,
    Agents,
    Social,
    Data,
    Ops,
    Visual,
    Security,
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

const GAME_NAMES: &str = "Game:
- can still jump just after running off a ledge -> coyote time (grace window after leaving ground)
- jump pressed just before landing still counts -> jump buffering / input buffering
- tiny freeze when a hit lands -> hitstop; one held frame showing the hit -> impact frame
- screen shakes on hits or explosions -> screen shake (trauma value that decays)
- camera shows more ahead of you -> camera look-ahead; camera follows with smooth lag -> camera damping
- tap for a small jump, hold for a high one -> variable jump height
- floaty moment at the top of a jump -> apex hang (reduced gravity near the apex)
- clipping a corner nudges you past it -> corner correction
- make it feel satisfying -> game feel / juice (layered feedback: sound, particles, shake)
- warning before an enemy attacks -> telegraphing (readable wind-up)
- what the player does over and over -> core loop
- how it gets harder -> difficulty curve; players who fall behind get help -> rubber-banding
- teach without a text tutorial -> FTUE (first-time user experience), teach by doing
- health or ammo shown inside the game world -> diegetic UI
- physics changes with the frame rate -> fixed timestep (simulation decoupled from rendering)
- hide online lag by guessing ahead -> client-side prediction; rewind and replay late input -> rollback netcode
- a stutter or one-frame freeze -> hitch; time allowed per frame -> frame budget";

const GAME_CRAFT: &str = "- coyote time, jump buffer -> short tunable windows, often around 0.1 s
- frame budget -> 16.7 ms at 60 fps, 8.3 ms at 120 fps
- feel values -> starting points to tune in playtests";

const GAME_COMPACT: &str = "Game: jump after leaving a ledge = coyote time; early press counts = input buffering; freeze on hit = hitstop; shake = screen shake (trauma); camera leads = look-ahead, lags = damping; hold to jump higher = variable jump height; float at top = apex hang; satisfying = juice; attack warning = telegraphing; repeated activity = core loop; frame-rate-proof physics = fixed timestep; stutter = hitch.";

const SYSTEMS_NAMES: &str = "Systems:
- safe to retry without doing it twice -> idempotency key (server deduplicates on a client-sent ID)
- each waits on the other forever -> deadlock; busy but no progress -> livelock; never gets a turn -> starvation
- nothing bad ever happens vs something good eventually does -> safety vs liveness
- every read sees the latest write -> linearizable; replicas agree after a delay -> eventual consistency
- all or nothing -> atomic transaction (partial failure rolls back)
- must always be true -> invariant
- true only because there was nothing to check -> vacuously true
- statuses and allowed moves between them -> explicit state machine
- store every change and rebuild from it -> event sourcing; who did what, when -> audit log
- on or off without deploying -> feature flag; emergency off switch -> kill switch
- keeps working with less when a dependency fails -> graceful degradation
- producer faster than consumer -> backpressure
- one query per item in a loop -> N+1 queries (fix: batching)
- who you are vs what you may do -> authentication (authn) vs authorization (authz)
- configures the system vs serves traffic -> control plane vs data plane
- slow from waiting on network or disk vs computing -> I/O-bound vs CPU-bound
- see it working in production -> observability (logs, metrics, traces); strip personal data -> PII redaction
- old and new data formats coexist -> schema versioning (backward/forward compatible)";

const SYSTEMS_CRAFT: &str = "- invariant checked on generated inputs -> property-based testing; random malformed inputs -> fuzzing
- break things on purpose -> chaos engineering (fault injection)";

const SYSTEMS_COMPACT: &str = "Systems: safe to retry = idempotency key; mutual wait = deadlock; no progress = livelock; latest write seen = linearizable vs eventual consistency; all or nothing = atomic transaction; always true = invariant; statuses = state machine; toggle without deploy = feature flag; reduced service = graceful degradation; overload = backpressure; query per item = N+1; who vs what allowed = authn vs authz.";

const AGENTS_NAMES: &str = "Agents:
- standing instructions the model always gets -> system prompt
- show it a few examples of good output -> few-shot examples
- make it answer in a fixed shape -> structured output (JSON schema)
- let the model call functions or APIs -> tool calling (tool definitions: name, description, parameters)
- how much it can read at once -> context window; choosing what goes into it -> context engineering
- answer from our documents, not memory -> grounding / retrieval-augmented generation (RAG)
- makes things up -> hallucination (ungrounded claim)
- test how good the outputs are -> eval (graded against a rubric; a model grader is LLM-as-judge)
- fixed set of known-good cases -> golden set; rerun them after every change -> regression eval
- rules it must not break, enforced outside the model -> guardrails
- keeps acting until the task is done -> agent loop (plan, call tools, observe, repeat)
- split work across helper agents at once -> subagents / parallel fan-out
- plan first, then do it -> plan-then-execute
- when it should stop -> done-when (acceptance criteria): be explicit about done-when
- what not to do or touch -> non-goals: state non-goals
- check its own work before saying it is finished -> verify before claiming
- a safe place to run commands -> sandbox; tools safe to call twice -> idempotent tools
- how much it may spend -> token budget; how random the output is -> temperature";

const AGENTS_CRAFT: &str =
    "- open-ended agent task -> stopping condition plus a step or token budget
- irreversible actions -> require approval before the agent runs them";

const AGENTS_COMPACT: &str = "Agents: standing instructions = system prompt; examples = few-shot; fixed shape = structured output; calls functions = tool calling; answers from documents = grounding (RAG); made up = hallucination; output tests = evals, golden set; must-not rules = guardrails; acts until done = agent loop; helpers = subagents; stop condition = done-when; not to do = non-goals; check first = verify before claiming.";

const SOCIAL_NAMES: &str = "Social:
- the opening that stops the scroll -> hook (first 1-3 s)
- how long people keep watching -> retention / watch time
- tell viewers what to do next -> CTA (call to action)
- text with the post -> caption; tags for discovery -> hashtags
- words shown on the video itself -> on-screen text (burned-in captions)
- the still image people tap on -> thumbnail (cover)
- a sudden change to win attention back -> pattern interrupt
- extra footage over the talking -> B-roll; cutting out pauses -> jump cut
- looks filmed by a real customer -> UGC (user-generated content) style
- vertical full-screen video -> 9:16 aspect ratio
- the popular audio or format -> trending sound / trend
- responding with your own video beside or after theirs -> duet / stitch
- recurring themes an account posts about -> content pillars; how often -> posting cadence";

const SOCIAL_CRAFT: &str = "- short-form structure -> hook, payoff, CTA
- sound-off viewing -> burned-in captions";

const SOCIAL_COMPACT: &str = "Social: opening seconds = hook; keep watching = retention; next step = CTA; post text = caption; text on the video = on-screen text; cover = thumbnail; attention reset = pattern interrupt; extra footage = B-roll; pause cut = jump cut; customer-made look = UGC; vertical = 9:16; popular audio = trending sound; reply video = duet/stitch; recurring themes = content pillars; how often = posting cadence.";

const DATA_NAMES: &str = "Data:
- users grouped by when they started -> cohort (cohort analysis)
- steps where users drop out -> funnel (conversion at each step)
- how many are still active over time -> retention curve
- a third factor driving both -> confounder (confounding variable)
- the trend flips when groups are combined -> Simpson's paradox
- could it be chance -> p-value; plausible range for the value -> confidence interval
- enough data to detect the effect -> statistical power (sample size)
- compare two versions with random assignment -> A/B test (randomized experiment)
- only looking at the ones that made it -> survivorship bias
- the model saw the answer while training -> data leakage
- data held back to check the model -> train/test split (holdout set)
- running total or rank within a group -> window function (OVER, PARTITION BY)
- what one row represents -> grain of the table
- a join multiplies rows and double-counts -> join fan-out
- what you slice by vs what you measure -> dimension vs metric
- repeats by week or season -> seasonality";

const DATA_CRAFT: &str = "- before trusting a join -> check row counts against the grain
- reporting a difference -> effect size with a confidence interval, not only a p-value
- deciding sample size -> power analysis before the test";

const DATA_COMPACT: &str = "Data: by start date = cohort; step drop-off = funnel; still active = retention curve; third factor = confounder; flips when combined = Simpson's paradox; chance = p-value; range = confidence interval; enough data = power; only survivors = survivorship bias; seen in training = leakage; held-back data = train/test split; rank in group = window function; one row = grain; row-multiplying join = fan-out.";

const OPS_NAMES: &str = "Ops:
- the reliability target -> SLO, measured by an SLI; failure allowed before changes freeze -> error budget
- the slowest 1 in 100 requests -> p99 latency (tail latency)
- switch traffic to a second full copy -> blue-green deploy; release to a small share first -> canary deploy
- go back to the last good version -> rollback
- servers and config defined in code -> infrastructure as code (IaC)
- the live setup no longer matches the code -> configuration drift
- step-by-step instructions for an alert -> runbook
- write-up after an incident, without blame -> blameless postmortem
- who gets paged -> on-call rotation; too many useless alerts -> alert fatigue
- add or remove servers with load -> autoscaling
- alive vs ready for traffic -> liveness vs readiness probe (health check)
- stop calling a failing dependency for a while -> circuit breaker
- see what is happening inside -> observability (logs, metrics, traces)
- how fast it recovers -> MTTR (mean time to recovery)
- repetitive manual operations work -> toil";

const OPS_CRAFT: &str = "- before applying a change -> plan or dry run, plus a rollback path
- paging -> alert on SLO burn rate, not on every error";

const OPS_COMPACT: &str = "Ops: reliability target = SLO/SLI; allowed failure = error budget; slowest requests = p99; swap copies = blue-green; small share first = canary; go back = rollback; servers in code = IaC; differs from code = drift; fix steps = runbook; incident write-up = blameless postmortem; too many alerts = alert fatigue; scale with load = autoscaling; alive vs ready = liveness/readiness probe.";

const VISUAL_NAMES: &str = "Visual:
- how close the camera is -> shot type (extreme close-up, close-up, medium, wide, establishing)
- looking up at, down on, or tilted -> camera angle (low, high, Dutch angle)
- camera moves toward the subject -> dolly-in / push-in; turns side to side -> pan; up and down -> tilt
- camera follows the subject -> tracking shot; rises -> crane shot; circles it -> orbit; shaky -> handheld
- zoomed-in portrait look -> long lens (85mm portrait); wider natural view -> 35mm
- background blurred -> shallow depth of field (bokeh is the blur's quality)
- warm low sunlight -> golden hour; light outlining the subject from behind -> rim light
- main light and the softer one filling shadows -> key light and fill light; lamps in the scene -> practicals
- visible beams of light in haze -> volumetric lighting
- overall color look -> color grade; old-film look -> film stock emulation (grain, halation)
- subject off-center on a grid -> rule of thirds; lines leading the eye -> leading lines
- shape of the frame -> aspect ratio (16:9, 9:16, 1:1)
- things to keep out -> negative prompt (where the tool supports one)
- the same result again -> fixed seed; match a look or picture -> style reference / image reference
- the same person across images or shots -> character consistency (reference images)
- how much moves in a video -> motion strength; set start and end images -> first frame / last frame";

const VISUAL_CRAFT: &str =
    "- prompt order -> subject, action, setting, then shot, camera, lighting, style
- review -> check hands, faces and text for artifacts";

const VISUAL_COMPACT: &str = "Visual: closeness = shot type; up/down/tilted = low/high/Dutch angle; moves toward = dolly-in; follows = tracking shot; circles = orbit; portrait zoom = long lens; blurred background = shallow depth of field; sunset light = golden hour; outline light = rim light; color look = color grade; off-center = rule of thirds; keep out = negative prompt; same person = character consistency.";

const SECURITY_NAMES: &str = "Security:
- what we protect, from whom, and how they get in -> threat model (assets, threat actors, attack vectors)
- everything an attacker can reach -> attack surface; where trusted meets untrusted -> trust boundary
- only the access a job needs -> least privilege; several independent layers -> defense in depth
- who you are vs what you may do -> authentication (authn) vs authorization (authz)
- change an ID in the URL and see someone else's data -> IDOR (broken access control)
- input run as a query, a command or model instructions -> injection (SQL, command, prompt injection)
- input runs as script in the page -> XSS (cross-site scripting)
- another site acts as the logged-in user -> CSRF (cross-site request forgery)
- the server is tricked into fetching internal URLs -> SSRF (server-side request forgery)
- keys and passwords kept out of code and changed regularly -> secrets management and rotation
- check what comes in vs escape what goes out -> input validation vs output encoding
- cap how often someone can try -> rate limiting
- a known published flaw and its score -> CVE (CVSS severity)
- risk from third-party packages -> supply-chain risk (SBOM, pinned versions)
- scrambled when stored or sent -> encryption at rest / in transit (key management)
- who did what, when -> audit log; collect only the personal data needed -> PII minimization
- report a flaw privately to the vendor first -> responsible disclosure";

const SECURITY_CRAFT: &str = "- each finding -> severity, evidence, affected component, fix
- each fix -> regression test that fails before and passes after";

const SECURITY_COMPACT: &str = "Security: protect what from whom = threat model; reachable parts = attack surface; trusted meets untrusted = trust boundary; minimum access = least privilege; layers = defense in depth; who vs what allowed = authn vs authz; others' data by ID = IDOR; input run as code = injection; script in page = XSS; forged request = CSRF; server fetches internal URL = SSRF; known flaw = CVE.";

// One worked example per pack, shown with the pack in both forms. Each is a pure
// rename and tighten of what the user said, so a copy of its shape cannot add
// scope. Invented for these packs; none is drawn from the eval cases.
const INTERFACE_EXAMPLE: &str = "Example (Medium): \"when you tap the profile picture show a small box next to it with the account options\" -> \"Popover anchored to the profile avatar, opened on tap, listing the account options.\"";
const MOTION_EXAMPLE: &str = "Example (Medium): \"make the settings panel slide in from the side with a little bounce at the end\" -> \"Settings drawer: enter transition from the side as a spring with a small bounce.\"";
const SOFTWARE_EXAMPLE: &str = "Example (Medium): \"if two people save at the same time one of the saves gets lost\" -> \"Race condition: when two users save concurrently, one save is lost.\"";
const PRODUCT_EXAMPLE: &str = "Example (Medium): \"as a manager I want to see which tasks are late so I can chase them, only that for the first version\" -> \"User story: As a manager, I want to see overdue tasks so that I can follow up. Scope: the first version (MVP) is this story only.\"";
const MARKETING_EXAMPLE: &str = "Example (Medium): \"the big line on the signup page should say it's free and quick and the button should say start now\" -> \"Signup page: headline says it is free and quick; CTA button reads 'Start now'.\"";
const WRITING_EXAMPLE: &str = "Example (Medium): \"check this paragraph for typos and grammar but don't change what it says\" -> \"Copyedit this paragraph for typos and grammar; do not change its content.\"";

const GAME_EXAMPLE: &str = "Example (Medium): \"let the player still jump for a moment after running off a platform, and count it if they hit jump just before landing\" -> \"Add coyote time after leaving a platform and jump buffering before landing.\"";
const SYSTEMS_EXAMPLE: &str = "Example (Medium): \"if the client retries the request the customer gets charged twice\" -> \"Make the charge request idempotent (idempotency key) so a client retry does not charge the customer twice.\"";
const AGENTS_EXAMPLE: &str = "Example (Medium): \"tell the agent to fix the failing tests, not touch anything else, and only say it's done after it ran them\" -> \"Fix the failing tests. Non-goals: no other changes. Done when the tests pass; verify before claiming.\"";
const SOCIAL_EXAMPLE: &str = "Example (Medium): \"start the video with the finished result so nobody scrolls past, then show how, and ask them to follow at the end\" -> \"Hook: open on the finished result; then show how; CTA: follow.\"";
const DATA_EXAMPLE: &str = "Example (Medium): \"the revenue doubled after I joined orders to customers, it's counting stuff twice\" -> \"Join fan-out: joining orders to customers double-counts rows and doubles revenue.\"";
const OPS_EXAMPLE: &str = "Example (Medium): \"put the new version on a few servers first and if errors go up switch back automatically\" -> \"Canary deploy of the new version with automatic rollback when the error rate rises.\"";
const SECURITY_EXAMPLE: &str = "Example (Medium): \"if I change the number in the invoice link I can see other customers' invoices\" -> \"IDOR (broken access control): changing the invoice ID in the URL exposes other customers' invoices.\"";
const VISUAL_EXAMPLE: &str = "Example (Medium): \"vertical clip where we get closer and closer to her face, background blurry, warm sunset light\" -> \"9:16 clip: slow dolly-in to a close-up of her face, shallow depth of field, golden-hour light.\"";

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
            Pack::Game => GAME_EXAMPLE,
            Pack::Systems => SYSTEMS_EXAMPLE,
            Pack::Agents => AGENTS_EXAMPLE,
            Pack::Social => SOCIAL_EXAMPLE,
            Pack::Data => DATA_EXAMPLE,
            Pack::Ops => OPS_EXAMPLE,
            Pack::Visual => VISUAL_EXAMPLE,
            Pack::Security => SECURITY_EXAMPLE,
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
            Pack::Game => GAME_NAMES,
            Pack::Systems => SYSTEMS_NAMES,
            Pack::Agents => AGENTS_NAMES,
            Pack::Social => SOCIAL_NAMES,
            Pack::Data => DATA_NAMES,
            Pack::Ops => OPS_NAMES,
            Pack::Visual => VISUAL_NAMES,
            Pack::Security => SECURITY_NAMES,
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
            Pack::Game => GAME_CRAFT,
            Pack::Systems => SYSTEMS_CRAFT,
            Pack::Agents => AGENTS_CRAFT,
            Pack::Social => SOCIAL_CRAFT,
            Pack::Data => DATA_CRAFT,
            Pack::Ops => OPS_CRAFT,
            Pack::Visual => VISUAL_CRAFT,
            Pack::Security => SECURITY_CRAFT,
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
            Pack::Game => GAME_COMPACT,
            Pack::Systems => SYSTEMS_COMPACT,
            Pack::Agents => AGENTS_COMPACT,
            Pack::Social => SOCIAL_COMPACT,
            Pack::Data => DATA_COMPACT,
            Pack::Ops => OPS_COMPACT,
            Pack::Visual => VISUAL_COMPACT,
            Pack::Security => SECURITY_COMPACT,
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
            Pack::Game => GAME_KEYS,
            Pack::Systems => SYSTEMS_KEYS,
            Pack::Agents => AGENTS_KEYS,
            Pack::Social => SOCIAL_KEYS,
            Pack::Data => DATA_KEYS,
            Pack::Ops => OPS_KEYS,
            Pack::Visual => VISUAL_KEYS,
            Pack::Security => SECURITY_KEYS,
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

// Game cues avoid words that ordinary interface requests use: "jump",
// "camera" and "controller" are absent, and "player" (a video player) is
// weight 1, so it needs a second game cue.
const GAME_KEYS: &[(&str, u32)] = &[
    ("game", 1),
    ("games", 1),
    ("gameplay", 2),
    ("game feel", 2),
    ("game design*", 2),
    ("game dev*", 2),
    ("video game*", 2),
    ("indie game*", 2),
    ("godot", 2),
    ("unity", 1),
    ("unreal", 1),
    ("platformer*", 2),
    ("roguelike*", 2),
    ("roguelite*", 2),
    ("metroidvania*", 2),
    ("rpg*", 2),
    ("npc*", 2),
    ("boss fight*", 2),
    ("level design*", 2),
    ("playtest*", 2),
    ("coyote time", 2),
    ("hitstop", 2),
    ("hit stop", 2),
    ("hitbox*", 2),
    ("hurtbox*", 2),
    ("screen shake", 2),
    ("screenshake", 2),
    ("camera shake", 2),
    ("netcode", 2),
    ("multiplayer", 2),
    ("gamepad*", 2),
    ("double jump*", 2),
    ("wall jump*", 2),
    ("respawn*", 2),
    ("speedrun*", 2),
    ("tick rate", 2),
    ("loot", 2),
    ("juic*", 1),
    ("player*", 1),
    ("player jump*", 2),
    ("character jump*", 2),
    ("jump height", 2),
    ("ledge*", 1),
    ("enemy", 1),
    ("enemies", 1),
    ("sprite*", 1),
    ("physics", 1),
    ("collision*", 1),
    ("frame rate", 1),
    ("framerate", 1),
    ("fps", 1),
    ("difficulty", 1),
    ("checkpoint*", 1),
];

const SYSTEMS_KEYS: &[(&str, u32)] = &[
    ("distributed", 2),
    ("microservice*", 2),
    ("idempoten*", 2),
    ("eventual consistency", 2),
    ("eventually consistent", 2),
    ("linearizab*", 2),
    ("consistency", 1),
    ("race condition*", 2),
    ("deadlock*", 2),
    ("livelock*", 2),
    ("starvation", 1),
    ("concurren*", 2),
    ("mutex*", 2),
    ("invariant*", 2),
    ("state machine*", 2),
    ("event sourc*", 2),
    ("audit log*", 2),
    ("feature flag*", 2),
    ("kill switch*", 2),
    ("graceful degradation", 2),
    ("backpressure", 2),
    ("back pressure", 2),
    ("n 1 quer*", 2),
    ("authn", 2),
    ("authz", 2),
    ("control plane", 2),
    ("data plane", 2),
    ("cpu bound", 2),
    ("i o bound", 2),
    ("observability", 2),
    ("pii", 2),
    ("replica*", 2),
    ("replication", 2),
    ("shard*", 2),
    ("failover", 2),
    ("load balanc*", 2),
    ("outage*", 2),
    ("schema version*", 2),
    ("property based", 2),
    ("fuzz*", 2),
    ("chaos engineering", 2),
    ("charged twice", 2),
    ("double charg*", 2),
    ("concurrently", 2),
    ("at the same time", 1),
    ("twice", 1),
    ("duplicate*", 1),
    ("transaction*", 1),
    ("atomic*", 1),
    ("queue*", 1),
    ("batch*", 1),
    ("authentication", 1),
    ("authorization", 1),
    ("tracing", 1),
    ("logging", 1),
    ("retry", 1),
    ("retries", 1),
    ("retried", 1),
    ("webhook*", 1),
    ("server*", 1),
    ("backend", 1),
];

// "Prompt" is weight 1 and "AI" and "model" are absent: nearly every
// Prompt-intent request may say them, including image-generation prompts.
const AGENTS_KEYS: &[(&str, u32)] = &[
    ("llm*", 2),
    ("agentic", 2),
    ("coding agent*", 2),
    ("ai agent*", 2),
    ("subagent*", 2),
    ("sub agent*", 2),
    ("system prompt*", 2),
    ("few shot", 2),
    ("tool call*", 2),
    ("tool use", 2),
    ("function calling", 2),
    ("structured output*", 2),
    ("context window*", 2),
    ("context engineering", 2),
    ("prompt engineering", 2),
    ("rag", 2),
    ("retrieval", 2),
    ("embedding*", 2),
    ("hallucinat*", 2),
    ("eval", 2),
    ("evals", 2),
    ("golden set*", 2),
    ("llm as a judge", 2),
    ("mcp", 2),
    ("chatbot*", 2),
    ("fine tun*", 2),
    ("agent loop*", 2),
    ("agent*", 1),
    ("prompt*", 1),
    ("token*", 1),
    ("temperature", 1),
    ("guardrail*", 1),
    ("rubric*", 1),
    ("json schema", 1),
    ("sandbox*", 1),
    ("assistant*", 1),
    ("inference", 1),
    ("done when", 1),
    ("non goals", 1),
];

const SOCIAL_KEYS: &[(&str, u32)] = &[
    ("tiktok*", 2),
    ("reel", 2),
    ("reels", 2),
    ("instagram", 2),
    ("youtube", 2),
    ("short form", 2),
    ("hashtag*", 2),
    ("b roll", 2),
    ("jump cut*", 2),
    ("ugc", 2),
    ("influencer*", 2),
    ("content creator*", 2),
    ("viral", 2),
    ("watch time", 2),
    ("9 16", 2),
    ("vertical video*", 2),
    ("content pillar*", 2),
    ("shorts", 1),
    ("hook*", 1),
    ("caption*", 1),
    ("thumbnail*", 1),
    ("creator*", 1),
    ("followers", 1),
    ("views", 1),
    ("retention", 1),
    ("trending", 1),
    ("posting", 1),
    ("video*", 1),
    ("clip", 1),
    ("clips", 1),
    ("duet*", 1),
    ("stitch", 1),
    ("on screen text", 2),
    ("content calendar*", 2),
];

// "Table", "data", "row" and "chart" are absent: interface requests use them.
const DATA_KEYS: &[(&str, u32)] = &[
    ("cohort*", 2),
    ("retention curve*", 2),
    ("confound*", 2),
    ("simpson*", 2),
    ("p value*", 2),
    ("confidence interval*", 2),
    ("statistical*", 2),
    ("sample size*", 2),
    ("survivorship", 2),
    ("data leak*", 2),
    ("train test", 2),
    ("holdout", 2),
    ("window function*", 2),
    ("dataset*", 2),
    ("data set*", 2),
    ("dataframe*", 2),
    ("pandas", 2),
    ("time series", 2),
    ("correlat*", 2),
    ("seasonal*", 2),
    ("outlier*", 2),
    ("overfit*", 2),
    ("feature engineering", 2),
    ("double count*", 2),
    ("data analy*", 2),
    ("data scien*", 2),
    ("funnel*", 1),
    ("churn*", 1),
    ("significan*", 1),
    ("a b test*", 1),
    ("training data", 1),
    ("regression", 1),
    ("causa*", 1),
    ("sql", 1),
    ("query", 1),
    ("queries", 1),
    ("join*", 1),
    ("notebook*", 1),
    ("metric*", 1),
    ("dimension*", 1),
    ("median", 1),
    ("average*", 1),
    ("forecast*", 1),
    ("spreadsheet*", 1),
    ("analy*", 1),
];

const OPS_KEYS: &[(&str, u32)] = &[
    ("slo", 2),
    ("slos", 2),
    ("sli", 2),
    ("slis", 2),
    ("error budget*", 2),
    ("p99", 2),
    ("p95", 2),
    ("canary", 2),
    ("blue green", 2),
    ("terraform", 2),
    ("pulumi", 2),
    ("ansible", 2),
    ("kubernetes", 2),
    ("k8s", 2),
    ("helm", 2),
    ("docker*", 2),
    ("infrastructure as code", 2),
    ("iac", 2),
    ("runbook*", 2),
    ("postmortem*", 2),
    ("post mortem*", 2),
    ("on call", 2),
    ("pager*", 2),
    ("paged", 2),
    ("autoscal*", 2),
    ("health check*", 2),
    ("readiness", 2),
    ("circuit breaker*", 2),
    ("mttr", 2),
    ("toil", 2),
    ("uptime", 2),
    ("downtime", 2),
    ("devops", 2),
    ("sre", 2),
    ("ci cd", 2),
    ("cluster*", 2),
    ("aws", 2),
    ("gcp", 2),
    ("azure", 2),
    ("nginx", 2),
    ("monitoring", 2),
    ("grafana", 2),
    ("prometheus", 2),
    ("datadog", 2),
    ("rollback*", 1),
    ("roll back", 1),
    ("drift", 1),
    ("incident*", 1),
    ("alert*", 1),
    ("container*", 1),
    ("pipeline*", 1),
    ("deploy*", 1),
    ("server*", 1),
    ("cloud", 1),
    ("latency", 1),
    ("observability", 1),
    ("load balanc*", 1),
    ("outage*", 1),
];

// "Camera", "photo" and "picture" are absent: interface requests use them
// (camera buttons, photo pickers, profile pictures).
const VISUAL_KEYS: &[(&str, u32)] = &[
    ("image generat*", 2),
    ("video generat*", 2),
    ("ai image*", 2),
    ("ai video*", 2),
    ("ai art", 2),
    ("ai generated", 2),
    ("text to image", 2),
    ("text to video", 2),
    ("image to video", 2),
    ("negative prompt*", 2),
    ("golden hour", 2),
    ("rim light*", 2),
    ("key light", 2),
    ("fill light", 2),
    ("volumetric", 2),
    ("depth of field", 2),
    ("bokeh", 2),
    ("dolly", 2),
    ("push in", 2),
    ("tracking shot*", 2),
    ("crane shot*", 2),
    ("wide shot*", 2),
    ("establishing shot*", 2),
    ("shot type*", 2),
    ("low angle", 2),
    ("high angle", 2),
    ("dutch angle", 2),
    ("rule of thirds", 2),
    ("leading lines", 2),
    ("color grad*", 2),
    ("colour grad*", 2),
    ("film stock", 2),
    ("film grain", 2),
    ("cinematic", 2),
    ("cinematography", 2),
    ("photorealistic", 2),
    ("style reference", 2),
    ("image reference", 2),
    ("character consistency", 2),
    ("consistent character*", 2),
    ("motion strength", 2),
    ("85mm", 2),
    ("first frame", 1),
    ("last frame", 1),
    ("35mm", 1),
    ("close up", 1),
    ("lens", 1),
    ("lighting", 1),
    ("shot", 1),
    ("shots", 1),
    ("aspect ratio", 1),
    ("seed", 1),
    ("generat*", 1),
    ("image", 1),
    ("images", 1),
];

// "Login", "sign in" and "password" alone do not select Security: login-page
// layout requests use them. "Password" is weight 1 and needs a second cue.
const SECURITY_KEYS: &[(&str, u32)] = &[
    ("threat model*", 2),
    ("attack surface", 2),
    ("trust boundar*", 2),
    ("least privilege", 2),
    ("defense in depth", 2),
    ("idor", 2),
    ("access control", 2),
    ("sql injection", 2),
    ("command injection", 2),
    ("prompt injection", 2),
    ("xss", 2),
    ("cross site", 2),
    ("csrf", 2),
    ("ssrf", 2),
    ("vulnerab*", 2),
    ("exploit*", 2),
    ("cve*", 2),
    ("cvss", 2),
    ("sbom", 2),
    ("supply chain", 2),
    ("pentest*", 2),
    ("penetration test*", 2),
    ("owasp", 2),
    ("security review*", 2),
    ("security audit*", 2),
    ("attacker*", 2),
    ("malicious", 2),
    ("phishing", 2),
    ("breach*", 2),
    ("session hijack*", 2),
    ("encrypt*", 2),
    ("responsible disclosure", 2),
    ("security", 1),
    ("secure", 1),
    ("injection*", 1),
    ("secret*", 1),
    ("api key*", 1),
    ("credential*", 1),
    ("rate limit*", 1),
    ("pii", 1),
    ("audit log*", 1),
    ("authn", 1),
    ("authz", 1),
    ("permission*", 1),
    ("sanitiz*", 1),
    ("password*", 1),
    ("hack*", 1),
];

const ALL: [Pack; 14] = [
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

pub(crate) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub(crate) fn word_matches(pattern: &str, word: &str) -> bool {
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
        Perspective::GameDeveloper => Some(Pack::Game),
        Perspective::AgenticEngineer => Some(Pack::Agents),
        Perspective::SocialMediaCreator => Some(Pack::Social),
        Perspective::DataAnalyst => Some(Pack::Data),
        Perspective::DevopsEngineer => Some(Pack::Ops),
        Perspective::AiVisualCreator => Some(Pack::Visual),
        Perspective::SecurityEngineer => Some(Pack::Security),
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
