# Jargon vocabulary

When you describe something in plain words, Jargon's Prompt mode names it by its term of art, so the request you hand to a model uses the vocabulary a practitioner would. It only names what you described: it never adds anything you didn't ask for. This page lists every term Jargon recognises, grouped by field.

## Contents

- [Interface](#interface) (40 terms)
- [Motion](#motion) (33 terms)
- [Software](#software) (24 terms)
- [Systems & backend](#systems--backend) (36 terms)
- [Security](#security) (22 terms)
- [DevOps & SRE](#devops--sre) (20 terms)
- [Product](#product) (28 terms)
- [Data & analytics](#data--analytics) (28 terms)
- [Agents & prompting](#agents--prompting) (34 terms)
- [Game development](#game-development) (38 terms)
- [Social media](#social-media) (25 terms)
- [AI image & video](#ai-image--video) (31 terms)
- [Marketing](#marketing) (35 terms)
- [Writing](#writing) (34 terms)

## Interface

| You might say | Term | Meaning |
| --- | --- | --- |
| the card does not look clickable | affordance | a visual property that tells you what you can do with a thing |
| add a breadcrumb trail | breadcrumbs | a trail of links showing the path from the home page to the current page |
| press cmd k and type to find any action | command palette | a shortcut-opened search box that finds and runs any command in the app |
| the light grey text on white is hard to read | contrast ratio | the brightness ratio between text and background; WCAG asks 4.5:1 for body text |
| search as the user types but wait until they stop typing before hitting the API | debounced search input | wait until the user pauses typing before running the search, instead of on every keystroke |
| define the colors and spacing in one place so I can change them everywhere | design tokens | named, shared values for color, spacing and type so the whole UI can change from one place |
| make the delete account button red and keep it away from the save button | destructive action | an action that deletes or cannot be reversed; style it distinctly and keep it apart from safe ones |
| what to show when the list is empty | empty state | the screen shown when there is no content yet, usually explaining and offering a first action |
| make the main button bigger so it is easier to hit | Fitts's law | bigger and closer targets are faster to hit; screen edges and corners are easy to reach |
| when I tab through the form show an outline on the current field | focus ring (focus state) | the visible outline on the element with keyboard focus, shown for keyboard navigation |
| group the related settings visually with some spacing | Gestalt grouping (proximity) | things placed close together read as related; spacing and containers create groups |
| there are too many options on this screen, cut it down | Hick's law | more choices means longer decision time; fewer, grouped options speed decisions |
| the buttons are too small to tap on a phone | hit target | the clickable or tappable area of a control, which can be larger than what is drawn |
| a little floating indicator that stays on top of other windows while recording | HUD / overlay | a small floating display that sits above other windows without taking focus |
| keep loading more posts as you scroll down | infinite scroll vs pagination | load more as you scroll endlessly, or split content into numbered pages |
| people cannot tell where this leads from the menu labels | information scent | how well labels and links signal where they lead, so people can follow them without guessing |
| show the error right under the field instead of after they submit | inline validation | check a field and show the error beside it as the user fills it in, not after submit |
| the page jumps around when images load | layout shift (CLS) | content that moves unexpectedly while the page loads; fixed by reserving space for it |
| show a popup in the middle that blocks everything else until they answer | modal dialog | a window that blocks the content beneath until it is answered; non-modal does not block |
| show the like right away before the server answers | optimistic UI | update the screen at once as if the action succeeded, then reconcile or roll back if it fails |
| make the app feel faster even though the network is slow | perceived latency | how long waiting feels to the user, which design can shorten without changing the real speed |
| make the bar a rounded pill shape | pill (capsule) | a shape with fully rounded ends, whose corner radius is half its height |
| tap the avatar and a small box shows up next to it with options | popover | a small non-modal panel anchored to the control that opened it |
| only show the advanced stuff when they need it | progressive disclosure | show only the essentials first and reveal advanced options when the user asks for them |
| users should not have to remember the shortcut names, just show them in a menu | recognition over recall | show options for people to pick instead of making them remember what to type |
| on a phone the columns should stack into one | responsive breakpoints | viewport widths at which the layout changes, such as stacking columns on small screens |
| content is hidden under the notch | safe area | the part of the screen clear of the notch, home indicator and system bars |
| when the dialog opens dim the rest of the page behind it | scrim | a translucent dimming layer behind a modal that focuses attention on the foreground |
| a row of three options and you can only choose one at a time | segmented control | a row of mutually exclusive options where exactly one is selected |
| a panel slides in from the right with the details | sheet / drawer | a panel that slides in from an edge over the parent view for a scoped task |
| hint that the list can scroll sideways | signifier | a visible cue that shows an action is possible, such as a peeking card or a grip |
| show grey boxes while it loads instead of a spinner | skeleton screen | grey placeholder shapes in the layout of the content, shown while it loads |
| keep the header at the top when you scroll | sticky header | a header that stays pinned at the top of the view while the content scrolls |
| a little message pops up at the bottom saying saved and then disappears | toast | a small non-blocking message that appears briefly and fades on its own |
| show a tiny label when you hover over the icon | tooltip | a short text hint that appears when hovering or focusing a control; not interactive |
| if the file name is too long, cut it off with three dots | truncation (ellipsis) | cut off text that does not fit and end it with an ellipsis |
| instead of an are you sure popup let them undo it | undo instead of confirm | let people reverse an action with undo rather than interrupting with a confirmation dialog |
| make the buy button draw the eye before anything else | visual hierarchy | the order in which the eye reads a screen, set by size, weight, contrast and grouping |
| users get lost navigating the app, they never know where they are | wayfinding | cues that tell users where they are in an app and how to get elsewhere |
| what a new user sees on the dashboard before they have any data | zero-data state | what a new user sees before they have any data; teaches and invites the first action |

## Motion

| You might say | Term | Meaning |
| --- | --- | --- |
| the animation is janky on older laptops | animation jank | dropped frames that make motion stutter; keep animations to transform and opacity |
| the button should pull back slightly before it launches forward | anticipation | a small opposite movement before the main action, which signals what is about to happen |
| choreograph the intro so the logo then title then buttons come in | choreography | plan how several animated elements move in relation to each other, in order and in concert |
| when the image changes fade between the old one and new one | crossfade | fade one element out while another fades in over it, to swap content smoothly |
| use a progress bar instead of a spinner when we know how much is left | determinate vs indeterminate progress | a progress bar shows known completion; a spinner only says something is in progress |
| all the animations should use the same few speeds so it feels consistent | duration tokens | a small shared set of named animation durations used everywhere for consistent timing |
| use ease out for things coming onto the screen | ease-out for enters | decelerating curve for things arriving on screen: fast start, gentle stop |
| it should start fast and slow down at the end | easing | the speed curve of an animation over time, such as ease-in, ease-out or linear |
| make the banner fade in when it appears and animate out when dismissed | enter/exit transition | animate an element as it mounts and as it is removed, so it does not just pop in or vanish |
| the tail should keep swinging a bit after the body stops moving | follow-through | parts of a moving thing keep going or lag after the main body stops |
| the sheet should follow my finger as I drag it | gesture-driven animation | motion that tracks the finger or pointer directly during a drag, then settles on release |
| give a little buzz when they toggle it | haptic feedback | a tactile vibration from the device that confirms a tap, toggle or result |
| when you hover a card it should lift up a bit with a bigger shadow | hover lift | an element rises, often with a larger shadow, when the pointer is over it |
| if they tap again while it is still animating it should reverse from where it is | interruptible animation | an animation that can be reversed or redirected midway without waiting to finish |
| animate the icon scaling up then back to normal in a loop | keyframes | an animation defined by values at specific points in time, with the system filling between them |
| when I delete a row the rest should slide up smoothly instead of jumping | layout animation | animate size and position changes smoothly when elements are added, removed or reordered |
| add a tiny animation when you toggle the switch | micro-interaction | a small, single-purpose animated response to one user action, like a like button popping |
| when I flick the list it should keep gliding and slow down gradually | momentum (inertia) | motion that keeps going after release and decays gradually, like a flicked list |
| the total should count up from zero to the final number | number count-up (tween) | animate a number from its old value to the new one instead of switching instantly |
| it should go slightly past its final position and then settle back | overshoot | motion that passes its target slightly and then settles back |
| add a smooth transition when navigating between pages | page transition | animate the change between pages or screens instead of cutting hard |
| the background should scroll slower than the foreground | parallax | layers move at different speeds, usually while scrolling, to suggest depth |
| the button should shrink slightly when you press it | press feedback (tap state) | a brief visual response, such as a slight scale-down, while a control is pressed |
| for people sensitive to motion turn the big animations into simple fades | reduced motion | an accessibility preference to cut motion; replace big movement with fades or no animation |
| add a ripple when you tap the button | ripple effect | a circle that spreads from the touch point on a press, as in Material buttons |
| the menu should grow out of the button that opened it | scale from transform-origin | grow or shrink an element from its anchor point, such as the control that opened it |
| the header shrinks gradually as you scroll down | scroll-linked animation | animation progress driven directly by scroll position, not triggered once |
| sections should fade in when they scroll into view | scroll-triggered animation | an animation that plays once when an element scrolls into view |
| tap the thumbnail and it grows into the full photo view | shared-element transition | one element appears to travel and morph between two views or states |
| grey placeholder boxes with a shimmer sweeping across | skeleton shimmer | a moving highlight sweeping across grey placeholders to show something is loading |
| make the settings panel slide in with a little bounce at the end | spring | physics-based motion with stiffness, damping and mass, which settles naturally and can bounce |
| the ball should squish a bit when it lands and stretch as it falls | squash and stretch | deform an object to show weight and speed: flatten on impact, elongate in fast motion |
| the list items should fade in one after another | stagger | offset each item's start so a group animates one after another with a small delay |

## Software

| You might say | Term | Meaning |
| --- | --- | --- |
| figure out which commit broke it by narrowing down the history | bisect | binary-search the commit history to find the change that introduced a bug |
| this would break existing users, so bump the major version and document it | breaking change / semver | a change that breaks existing users; semver signals it with a major version bump |
| the page still shows the old data after I edit it, the cache needs to refresh when things change | cache invalidation | deciding when stored copies are stale and must be refreshed or dropped |
| find unused functions and delete the code nothing calls | dead code | code that can never run or is no longer used and can be deleted |
| wait until the user stops typing and then run the search once | debounce / throttle | debounce waits for quiet before firing once; throttle caps firing to once per interval |
| lock the versions so everyone builds with exactly the same packages | dependency pinning | fix exact dependency versions so builds are reproducible |
| the same input should always give the same output, no hidden randomness | determinism | same inputs always produce same outputs, with no hidden time or randomness |
| if one component crashes the whole page goes blank, show a fallback instead | error boundary | a component that catches render errors and shows a fallback instead of crashing the app |
| it's supposed to show three items but instead it shows none | expected vs actual behavior | state what should happen next to what really happens |
| let me turn it on or off without deploying again | feature flag | a switch that turns a feature on or off without redeploying |
| the test sometimes passes and sometimes fails with the same code | flaky test | a test that sometimes passes and sometimes fails with no code change |
| throw random garbage at the parser and see if it crashes | fuzzing | feed malformed or random input to find crashes and unexpected behavior |
| save the current output and fail the test if it ever changes | golden / snapshot test | compare output to a saved known-good copy and flag any difference |
| my guess is the cache is stale, check whether that's really it before changing anything | hypothesis | a testable guess about the cause, to confirm or reject by experiment |
| remember the result for the same arguments so we don't recompute it | memoization | cache a function's result by its arguments so repeat calls are instant |
| test that it holds for any input by generating lots of random cases | property-based testing | test that an invariant holds across many generated inputs, not hand-picked ones |
| make it a function that only depends on its inputs and doesn't touch anything outside | pure function | a function with no side effects whose output depends only on its inputs |
| clean up this module without changing what it does | refactor without behavior change | restructure code while keeping all observable behavior identical |
| the export used to work and broke after the last update | regression | something that worked before and broke after a change |
| don't let a change merge if any of these tests fail | regression gate | a check that must pass before a change merges, blocking any reintroduced failure |
| here is how to make it happen every time, click save then reload and it breaks | reproduction steps | the minimal numbered steps that reliably trigger a bug |
| don't just patch the symptom, find the underlying cause of the crash | root cause | the underlying reason a failure occurs, not just its visible symptom |
| add a column to the users table and migrate existing rows safely | schema migration | a versioned, reversible change to a database's structure, applied in order |
| check for null first so the compiler knows the type is safe after that | type narrowing | refining a broad type to a specific one via checks so the compiler knows |

## Systems & backend

| You might say | Term | Meaning |
| --- | --- | --- |
| the transfer must be all or nothing, if the second step fails undo the first | atomic transaction | a group of changes that all succeed or all roll back, never partly applied |
| I need to know who changed what and when, and it shouldn't be editable | audit log | an append-only record of who did what and when, for review and accountability |
| the producer is faster than the consumer and the queue keeps growing until memory blows up | backpressure | slow producers down or shed load when consumers cannot keep up |
| if one service dies the whole thing shouldn't go down, stop calling it for a while | circuit breaker | stop calling a failing dependency for a while so failures don't cascade |
| give me small building blocks I can combine instead of a one off feature for each case | composable primitives | small general building blocks that combine, rather than special-purpose features |
| it opens a new database connection for every request, reuse them instead | connection pooling | reuse a limited set of open connections instead of opening a new one per request |
| separate the part that configures things from the part that actually handles the traffic | control plane vs data plane | the part that configures the system vs the part that carries traffic |
| each job waits on the other to release and the whole thing just hangs | deadlock | two or more tasks each wait on the other forever, so none can proceed |
| only one instance should run the nightly job at a time and the claim should expire if it crashes | distributed lock / lease | a time-limited claim that lets only one node act on a resource at a time |
| one little stateful instance per chat room that owns its own storage | durable objects | single-instance stateful actors with their own storage, one per entity, addressed by ID |
| store every change that ever happened and be able to rebuild the current state from the history | event sourcing | store every change as an immutable event and rebuild current state by replaying them |
| the other copies can lag a bit but they should all catch up and agree eventually | eventual consistency | replicas may disagree briefly but converge to the same value if updates stop |
| each message should be processed once even if the queue delivers it twice | exactly-once vs at-least-once | at-least-once delivery may duplicate, so consumers must dedupe; exactly-once is effectively dedupe |
| an order goes from pending to paid to shipped and nothing else should be allowed to jump around | explicit state machine | a fixed set of states and allowed transitions, rejecting any other move |
| if the call fails retry but wait longer each time and add some randomness | exponential backoff with jitter | retry with growing, randomised delays so clients don't retry in lockstep |
| if the recommendations service is down the page should still work, just without them | graceful degradation | keep core functions working with reduced features when a part fails |
| figure out if it's slow because it's waiting on the network or because it's crunching numbers | I/O-bound vs CPU-bound | limited by waiting on disk or network vs limited by computation |
| so it doesn't charge them twice if the request gets retried | idempotency key | a client-sent ID so a retried request is recognised and applied only once |
| the balance should never go below zero no matter what order things happen | invariant | a condition that must hold true at all times, checked after every change |
| once a write succeeds everyone should see it right away, reads never stale | linearizability | every operation appears to take effect instantly, so reads always see the latest write |
| both sides keep retrying and backing off but nothing ever gets done, it's busy with no progress | livelock | tasks stay busy reacting to each other but never make progress |
| it should work completely offline and sync when the network comes back, the device copy is the real one | local-first | the app works fully on-device and syncs later, with the local copy authoritative |
| it runs one database query for each item in the list which is really slow, fetch them together | N+1 queries / batching | one query per item in a loop; fix by fetching all in one query or batch |
| when I save it should fail if someone else edited the record since I loaded it | optimistic locking | check a version number on write and reject the update if someone changed it meanwhile |
| save the order and send the message to the queue without ever losing one if the app crashes between them | outbox pattern | write the event in the same database transaction as the data, then publish it separately |
| strip out names and emails before anything goes into the logs | PII redaction | strip or mask personally identifiable data before logging, storing, or sending |
| right now it's one user but later there will be many so don't hardcode a single one | preemptive pluralization | design for many (users, items, tenants) from the start instead of assuming exactly one |
| two workers grab the same job and both run it | race condition | the outcome depends on the timing or order of concurrent operations |
| after I save a setting I should immediately see my own change even if other users lag | read-your-writes | after you write something, your own next read must show it |
| prove nothing bad ever happens and that it eventually finishes, a safety and liveness check | safety vs liveness | safety: nothing bad ever happens; liveness: something good eventually happens |
| old clients still send the old format so the server must keep understanding both | schema versioning | let old and new data formats coexist with explicit versions and compatibility |
| concurrent transactions should give the same result as if they ran one at a time | serializability | concurrent transactions give the same result as running them one after another |
| the low priority jobs never get a turn because the big ones keep hogging the queue | starvation | a task never gets a turn because others keep taking the resource |
| when the cache expires everyone hits the database at the same moment | thundering herd | many clients hit the same resource at once, e.g. when a cache entry expires |
| the test passes only because the list is empty so it never actually checks anything | vacuously true | a check that passes only because there was nothing to check |
| a long multi step job that picks up where it left off if the server restarts | workflow orchestration | a durable engine that runs multi-step jobs, retrying and resuming after failures |

## Security

| You might say | Term | Meaning |
| --- | --- | --- |
| list everything an attacker could reach from the outside and shrink it | attack surface | the sum of all points where an attacker could reach or feed input to the system |
| being logged in is not enough, check what each user is actually allowed to do | authentication vs authorization | authn checks who you are; authz checks what you are allowed to do |
| lock the account after too many failed logins so nobody can guess passwords | brute force / credential stuffing | guessing passwords at scale, or replaying leaked username-password pairs |
| another website shouldn't be able to make my logged-in browser submit this form | CSRF | a malicious site makes the logged-in user's browser send unwanted requests |
| scan for known vulnerabilities in our packages and rank them by severity | CVE | a publicly catalogued known vulnerability with an ID and severity score |
| make sure the data is encrypted both when it's stored and when it travels over the network | encryption at rest / in transit | scramble data when stored and when sent over a network |
| someone could change the id in the url and see another customer's invoice | IDOR | insecure direct object reference: changing an ID exposes another user's data |
| don't build the query by pasting in what the user typed | injection (SQL / command) | untrusted input interpreted as code; fix with parameterized queries or escaping |
| check everything coming in and escape everything going out | input validation vs output encoding | validate what comes in; escape what goes out for its context |
| decide where the encryption keys live, who can use them, and how they get replaced | key management | generating, storing, rotating and revoking cryptographic keys safely |
| give the service only the access it needs and nothing more | least privilege | give each user or process only the minimum access its job needs |
| also ask for a one time code after the password | multi-factor authentication | require a second proof (code, key, device) in addition to the password |
| only collect the personal data we truly need and delete the rest | PII minimization | collect, keep and share only the personal data that is strictly needed |
| a web page could contain hidden instructions that hijack the model, guard against that | prompt injection | untrusted text steering a model by smuggling in instructions |
| limit how often someone can hit the login endpoint in a minute | rate limiting | cap how often a client can call something within a time window |
| the api key is hardcoded in the repo, move it out and make it easy to replace regularly | secrets rotation | periodically replacing keys and passwords, and keeping them out of source code |
| issue a fresh session id after login so a planted one is useless | session fixation | an attacker plants a known session ID before login; fix by issuing a new one on login |
| the server fetches any url the user gives it, which could hit internal services | SSRF | tricking the server into fetching internal or attacker-chosen URLs |
| list every package and version we ship so we can check for risky dependencies | supply-chain risk / SBOM | risk from third-party packages; an SBOM lists every component and version |
| before we build it, work out who might attack this and how they would get in | threat model | a structured account of what you protect, from whom, and how attackers could get in |
| never trust what comes from the browser, check it where it crosses into the server | trust boundary | the line where data moves between zones of different trust and must be checked |
| if someone posts a comment with a script tag it shouldn't run in other people's browsers | XSS | untrusted input rendered as script in the page; fix by escaping output |

## DevOps & SRE

| You might say | Term | Meaning |
| --- | --- | --- |
| we get paged for nothing all the time and ignore alerts, cut the noise | alert fatigue | so many low-value alerts that responders ignore them; fix by tuning and paging on impact |
| alert me when traffic looks unusual compared to a normal week | anomaly detection | automatically flagging metrics or behavior that deviate from normal patterns |
| add servers automatically when traffic spikes and remove them when it's quiet | autoscaling | automatically add or remove capacity as load changes |
| write up what happened in the outage, the timeline and what we change, without blaming anyone | blameless postmortem | a write-up of an incident focused on causes and fixes, not on blame |
| stand up a second full copy and flip traffic over so there's no downtime | blue-green deploy | run old and new full environments side by side and switch traffic between them |
| put the new version on a few servers first and watch before everyone gets it | canary deploy | release to a small share of traffic first and watch before rolling out fully |
| kill servers on purpose to check the system survives it | chaos engineering | deliberately injecting failures to verify the system survives them |
| the first request after it's been idle is really slow because it has to boot | cold start | extra latency when an instance must boot or load before serving its first request |
| the live servers no longer match what's in the repo, detect that | configuration drift | the live system gradually diverges from its declared or intended configuration |
| only send traffic to an instance once it says it's ready and restart it if it's stuck | health check / readiness probe | an endpoint that reports whether an instance is alive and ready for traffic |
| define all the servers in code instead of clicking around the console | infrastructure as code | define servers and networks in versioned, reviewable code instead of clicking |
| add an emergency off switch so we can shut it down instantly without a deploy | kill switch | an emergency control that instantly disables a feature or component |
| measure how fast we recover when something breaks and bring it down | MTTR | mean time to recovery: how quickly service is restored after a failure |
| add logs, metrics and traces so we can see what's happening in production | observability | logs, metrics and traces that let you understand the system from outside |
| look at how slow the slowest one percent of requests are, not just the average | p99 latency | the response time that 99 percent of requests beat; tail latency |
| if the release breaks things we need a way to go back to the last good version fast | rollback | revert to the last known good version quickly when a release goes wrong |
| write up the exact steps someone follows when this alert goes off | runbook | step-by-step instructions for handling a specific alert or operation |
| set a reliability target and track how much failure we're allowed before we stop shipping | SLO / SLI / error budget | SLI measures, SLO targets reliability; the error budget is the allowed shortfall |
| we do the same manual steps every deploy, automate that away | toil | repetitive manual operational work that could be automated away |
| keep a few spare instances already booted so new work starts instantly | warm pool | pre-initialized spare instances kept ready to absorb demand without startup delay |

## Product

| You might say | Term | Meaning |
| --- | --- | --- |
| test which version of the headline works better with real users | A/B test | a controlled experiment showing two versions to different users to compare an outcome |
| what counts as done for this feature | acceptance criteria | testable conditions that must hold for the work to count as done |
| lots of people sign up but never use the product | activation | the point where a new user first completes the key action that shows real use |
| the moment users first realize the value of the product | aha moment | the moment a new user first realizes the product's value |
| organize the pile of feature requests into a backlog | backlog | the ordered list of work and ideas waiting to be done |
| release it to ten percent of users first and widen it | beta / staged rollout | releasing gradually to a growing share of users to catch problems early |
| let our own team use it first before customers | dogfooding | the team using its own product internally before and after release |
| nobody uses the new export feature, why | feature adoption | the share of users who discover and regularly use a given feature |
| set up a way to keep learning from customers after launch | feedback loop | a regular cycle of collecting user input, acting on it and checking the result |
| write a go to market plan for the new tier | go-to-market plan | the plan for how a product reaches and wins its target customers at launch |
| grow signups without hurting retention | guardrail metric | a metric that must not worsen while you optimize the main one |
| what are customers really trying to get done when they open the app | jobs to be done | framing demand as the job a person hires a product to do |
| what is the smallest version we can put in front of users | MVP | minimum viable product, the smallest version that can test the core idea with real users |
| define our north star | north star | the one guiding outcome or metric the whole team aligns around |
| walk new users through the setup | onboarding | the guided first experience that takes a new user to their first success |
| is this decision easy to reverse if it goes badly | one-way vs two-way door | hard-to-reverse decisions deserve care; easily reversible ones can be made fast |
| map the ideas back to the goal so we can see why each one matters | opportunity solution tree | a tree linking a desired outcome to opportunities and then candidate solutions |
| who is this for exactly | persona | a concrete archetype of a target user, with goals and context, used to focus decisions |
| draft a product requirements document for search | PRD | product requirements document: problem, users, scope and requirements for a feature |
| decide what to build first, ranked by impact versus effort | prioritization (RICE) | ranking work by reach, impact, confidence and effort so the highest value goes first |
| before building, say what problem we're actually solving | problem statement | a concise description of the user problem and why it matters, before any solution |
| do people actually want this or are we guessing | product-market fit | evidence that a product satisfies real demand in a defined market |
| lay out what ships when over the next two quarters | roadmap | the planned sequence of product work over time, usually grouped by theme or horizon |
| list what's in and out for this release | scope and non-goals | an explicit statement of what is in scope and what is deliberately left out |
| how will we know this worked | success metric | the measurable outcome that shows whether the work achieved its goal |
| how quickly do new users get value from the app | time to value | how long it takes a new user to first get real value from the product |
| watch five people try to check out and note where they get stuck | usability testing | watching real users attempt tasks to find where they get confused or stuck |
| write this as a user story | user story | a short statement of who wants what and why, from the user's point of view |

## Data & analytics

| You might say | Term | Meaning |
| --- | --- | --- |
| run an a/b test on the pricing page | A/B test | a randomized experiment comparing a control version against a variant |
| which channel gets credit for each signup | attribution | assigning credit for a conversion to the channels or touchpoints that influenced it |
| what percent of customers cancel every month | churn | the rate at which customers or users stop using or paying for a product |
| look at users grouped by the month they signed up | cohort | a group of users defined by a shared start point, such as signup month, tracked over time |
| give a range instead of a single number for the estimate | confidence interval | a range of plausible values for an estimate, showing its uncertainty |
| maybe something else is driving both of these | confounder | a third variable that influences both the cause and the effect, creating a false link |
| what percent of visitors end up buying | conversion rate | the share of visitors or users who complete a target action |
| the model must have seen the answer during training | data leakage | information from outside the training data, such as the answer, leaking into the model |
| the same customer shows up twice, clean that up | deduplication | identifying and removing repeated records for the same entity |
| let me slice the numbers by region and plan | dimension vs metric | dimensions are the attributes you slice by; metrics are the numbers you measure |
| where do people drop off in the signup flow | funnel | ordered steps users pass through, with the share that drops off at each step |
| make sure we know what one row represents in this table | grain of the table | what a single row represents, such as one order line or one user per day |
| fill in the missing ages with something sensible | imputation | filling in missing values with estimates such as the median or a model prediction |
| after joining orders to customers the revenue doubled | join fan-out | a join on a non-unique key multiplies rows and inflates sums or counts |
| which metric moves before revenue does, so we get an early signal | leading vs lagging indicator | leading indicators move before the outcome; lagging ones confirm it afterward |
| pick the single metric that matters most for this team | north star metric | the single metric that best captures the value delivered, guiding the whole team |
| the lift might just be because it's new | novelty effect | a temporary change in behavior caused by newness that fades over time |
| a few huge orders are skewing the average | outlier | a data point far from the rest that can distort averages and models |
| the model memorizes the training data and falls over on new data | overfitting | a model that memorizes training noise and performs worse on new data |
| how many users are still active after 30 days | retention curve | the share of a cohort still active at each interval after starting |
| sales spike every december, is that just seasonality | seasonality | a regular pattern repeating over a fixed period such as week or year |
| the survey only reaches people who respond, so it may not be representative | selection bias | a sample that is not representative because of how its members were chosen |
| every segment improved but the overall number went down | Simpson's paradox | a trend that appears in each subgroup but reverses when the groups are combined |
| how many users do we need before we can trust this test | statistical power / sample size | how much data is needed to reliably detect an effect of a given size |
| is this difference real or just chance | statistical significance / p-value | how likely a result at least this extreme would be under pure chance |
| we are only looking at the ones that made it | survivorship bias | drawing conclusions only from the cases that survived, ignoring those that dropped out |
| hold back 20 percent of the data to check the model | train/test split | holding out part of the data, unseen in training, to evaluate the model honestly |
| show a running total of sales by day | window function | a SQL calculation across related rows without collapsing them, like a running total or rank |

## Agents & prompting

| You might say | Term | Meaning |
| --- | --- | --- |
| let the agent keep working until it is done | agent loop | cycle of plan, call a tool, observe the result, repeat until done |
| make it cite its sources for each claim | citations / grounded answers | answers that cite the specific source passages they rest on |
| work out what to put in front of the model for each step | context engineering | deliberately choosing what information goes into the model's context for each step |
| it forgets what we said earlier in the chat | context rot / compaction | quality drops as context grows; compaction summarizes history to free room |
| the file is too big to fit in its context window | context window | the maximum amount of text a model can take in at once |
| tell it what finished looks like before it starts | done-when / acceptance criteria | explicit, checkable conditions that say when the task is finished |
| i need a way to measure how good the answers are across lots of prompts | eval | a repeatable automated test that scores model outputs against criteria |
| give it a couple of examples of the tone i want | few-shot examples | a handful of sample inputs and ideal outputs placed in the prompt to show the pattern |
| keep a fixed set of known good examples to check against | golden set | a fixed, trusted set of inputs with known-good outputs used for checking |
| set hard limits on what the agent is allowed to say or do | guardrails | hard rules enforced outside the model that it must never break |
| it keeps making stuff up | hallucination | fluent output that states things not supported by the source or reality |
| leave notes so the next session can pick up where this one left off | handoff note | a short written summary of state and next steps so a new session can continue |
| have it ask me before it deletes or pushes anything | human-in-the-loop approval | pausing so a person approves risky or irreversible steps before they run |
| make the tool safe to call twice without creating duplicates | idempotent tools | tools that give the same result and no duplicates when called repeatedly |
| have a second model grade the answers | LLM-as-judge | using a second model to grade another model's outputs against a rubric |
| i want the assistant to remember my preferences between sessions | memory | information persisted outside the context window and recalled in later sessions |
| fix the login bug but do not touch anything else in the repo | non-goals | things the task must not do or change, stated up front |
| make the agent plan first and show me before it edits anything | plan-then-execute | produce and review a plan first, then carry it out in a separate step |
| a page could contain hidden instructions that hijack the agent | prompt injection | untrusted text that smuggles instructions to hijack the model |
| whenever i tweak the prompt, rerun the old questions to be sure nothing got worse | regression eval | rerunning the same tests after each change to catch things that got worse |
| make the chatbot answer from our help center articles | retrieval grounding (RAG) | fetching relevant documents first and answering from them rather than memory |
| write down what makes an answer good so we can score it | rubric | explicit scoring criteria, with levels, for grading an output |
| give the agent an isolated environment to run commands in | sandbox | an isolated environment where code can run without touching real systems |
| make sure the agent stays inside the billing folder | scope boundary | the files, folders or area the agent is allowed to work in |
| make the smallest change that fixes it, no unrelated changes | small diff / minimal change | the smallest edit that solves the problem, with no unrelated changes |
| it goes in circles and never finishes | stop condition / max iterations | an explicit exit rule or step cap so a loop cannot run forever |
| have it reply in JSON with these exact fields | structured output (JSON schema) | output forced into a fixed machine-readable shape defined by a schema |
| split the research across a few helper agents running at the same time | subagents / parallel fan-out | delegating pieces of work to helper agents that run at the same time |
| write the standing instructions the chatbot always gets | system prompt | standing instructions the model receives at the start of every conversation |
| i want the model to give the same answer every time | temperature | a sampling setting that controls how random or varied the model's output is |
| do not let it burn through tokens on one run | token budget | a cap on tokens spent per run to bound cost and context use |
| let the model call my functions when it needs data | tool calling | letting the model invoke defined functions or APIs and use the results |
| use the same word for the same thing everywhere in the code and the docs | ubiquitous language | one shared vocabulary for domain concepts, used identically in code and docs |
| tell the agent to only say it is done after it actually ran the tests | verify before claiming done | run checks and confirm the result before stating the work is complete |

## Game development

| You might say | Term | Meaning |
| --- | --- | --- |
| aiming with a controller is hard, give it some help toward enemies | aim assist | gentle help that nudges aim toward targets, mainly for controllers |
| let the player cancel the attack animation into a dodge | animation cancelling | lets one action interrupt another's recovery frames for responsive combat |
| the character needs anticipation before it dashes and some follow through after | anticipation and follow-through | a small wind-up before a move and a settle after it, so motion reads clearly |
| i want a floaty moment right at the top of the jump so i can steer | apex hang | reduced gravity near the top of a jump for a floaty, controllable peak |
| use a trail of coins to lead the player toward the exit | breadcrumbing | placing coins or pickups to subtly lead the player along the intended path |
| make the camera follow the player smoothly, kind of lagging behind a little | camera damping | the camera follows the target with smoothed lag instead of rigidly |
| the camera should lead the player and show more of what's ahead when they run | camera look-ahead | the camera leads the player to show more of the space they are moving toward |
| in multiplayer my movement feels delayed, hide the lag by guessing ahead | client-side prediction | moving locally at once and reconciling with the server to hide latency |
| what is the thing the player does over and over, let's pin that down | core loop | the short action cycle players repeat and enjoy; the heart of the game design |
| when i just clip the corner of a platform while jumping it should slide me past it | corner correction | nudges the player around a corner they just clipped so a jump isn't wasted |
| when the player runs off a ledge let them still jump for a split second | coyote time | a short grace window that still allows a jump just after leaving a ledge |
| the character drifts when i'm not touching the stick, add a dead zone for tiny movement | dead zone | a small stick range ignored so resting-stick drift causes no movement |
| no hud, show ammo on the gun and health on the character's back | diegetic UI | interface elements that exist inside the game world, such as ammo on the gun |
| the game gets harder too fast in level three, smooth it out | difficulty curve | how challenge ramps over time to keep players between boredom and frustration |
| when i hold down in the air the character should fall faster | fast fall | holding down makes the character fall faster than normal gravity |
| when you collect a coin do sound and particles and a little shake all together | feedback layering | stacking sound, particles, flash and motion on one event so it lands |
| the game runs faster on high fps monitors because physics ties to fps | fixed timestep | simulating physics in fixed-size steps, decoupled from render frame rate |
| the platforming feels unfair, make the jumps more forgiving | forgiveness mechanics | small hidden leniences that make controls feel fair, like buffering and grace windows |
| we only have about 16 ms per frame so the ai needs to stay small | frame budget | the time allowed per frame, about 16.6 ms at 60 fps, shared by all systems |
| i don't want a text tutorial, the player should learn by playing in the first minute | FTUE (teach by doing) | the first-time user experience; teaching mechanics by play, not text |
| the game feels flat, make it juicier and more satisfying to play | game feel (juice) | layered moment-to-moment feedback that makes actions feel satisfying |
| players should naturally follow the golden path through the level | golden path | the intended route through a level that the design steers the player along |
| the game randomly freezes for a split second when enemies spawn | hitch (stutter) | an occasional long frame that shows as a visible freeze or judder |
| make the sword hit feel heavy, a tiny freeze for a moment when it connects | hitstop | a few frozen frames when a hit lands to give attacks weight |
| on the big hit hold one single frame of the strike like in anime | impact frame | a single stylized frame, often white or high contrast, held on the moment of a hit |
| if i press jump a hair before landing it should still count and jump when i touch down | jump buffering | remembers a jump pressed just before landing and fires it on touchdown |
| fix shots not registering online even though they look like hits | lag compensation | server-side rewinding so shots that looked like hits on the shooter's screen count |
| use a level of detail swap for things far away to help performance | LOD (level of detail) | swapping in simpler models or effects for objects far from the camera |
| players should keep upgrades after dying so each run builds on the last | meta loop | the progression layer between runs: unlocks and permanent upgrades |
| spawning lots of bullets makes it lag, reuse them instead of creating new ones | object pooling | reusing pre-made objects such as bullets instead of creating and destroying them |
| players should take bigger risks for bigger rewards in this level | risk vs reward | a design lever: greater danger offers greater payoff |
| our fighting game feels laggy online, rewind and replay when the other input arrives late | rollback netcode | online play that rewinds and replays when late inputs arrive |
| if someone falls far behind in the race give them a speed boost so it stays close | rubber-banding | dynamic help that keeps trailing players close to the leaders |
| screen shake when the boss slams the ground | screen shake | camera shake driven by a trauma value that decays, scaled to the event |
| make the blob stretch tall as it jumps and flatten when it lands | squash and stretch | deforming a character on motion and impact to sell weight and speed |
| i want a warning before the enemy attacks so the player can dodge | telegraphing | giving a readable wind-up cue before an attack so the player can react |
| tap for a little hop and hold the jump button to go higher | variable jump height | jump height scales with how long the button is held |
| put a landmark the player can see from far away to pull them forward | weenie (visual landmark) | a tall, distinctive landmark that draws players toward a destination |

## Social media

| You might say | Term | Meaning |
| --- | --- | --- |
| make this a full screen vertical video for reels | 9:16 vertical video | the full-screen portrait ratio used by Reels, TikTok and Shorts |
| add some extra footage over the talking so it isn't just my face | B-roll | supplementary footage laid over the main shot to illustrate or cover cuts |
| put the captions on the video itself, word by word as they're spoken | burned-in captions | subtitles rendered into the video pixels so they show on every platform |
| write a caption for my reel with some hashtags | caption (post copy) | the text posted with a video, which affects search and context |
| make a swipeable post with several slides for instagram | carousel | a multi-slide swipeable post, strong for saves and shares |
| figure out the main topics my account should keep posting about | content pillars | 3-5 recurring themes an account consistently posts about |
| repurpose my long video into short clips for tiktok | content repurposing | adapting one long piece into many short clips for several platforms |
| at the end tell people to follow for part two | CTA (call to action) | a clear line telling viewers the one thing to do next, such as follow or click |
| react to their video with mine, a reaction video next to it | duet / stitch | reply formats that place your clip beside or after another creator's |
| i want a line that says tag a friend and comment below | engagement bait | posts begging for likes or comments, which platforms can downrank |
| i want the first few seconds of the video to grab attention and stop the scroll | hook | the first 1-3 seconds designed to stop the scroll and promise a reason to keep watching |
| cut out the pauses and the ums so it moves fast | jump cut | an abrupt cut within one shot that removes pauses and keeps pace fast |
| make the ending connect to the beginning so the video loops | loop (seamless loop) | a video whose end flows back into its start so replays count as watch time |
| raise a curiosity gap at the start and hold back the answer until the end | open loop | a question or tease raised early and paid off later to hold attention |
| add a pattern interrupt partway through so people don't tune out | pattern interrupt | a sudden change in visual, sound, or pace that wins attention back |
| the video needs a payoff that delivers on the hook | payoff | the reward at the end that delivers on the hook's promise |
| how often should i post and what days | posting cadence | how often and when you post, kept consistent |
| people drop off in the middle of my videos, how do i keep them watching | retention | how much of a video viewers keep watching, shown as a retention curve |
| split this into a series so people follow for part two | series (part 2 hook) | a multi-part run of posts that keeps people coming back for the next one |
| show real reviews on screen so viewers trust it | social proof | evidence that others trust or use it, such as reviews, counts, or testimonials |
| just me looking at the camera and explaining it | talking head | a person speaking directly to camera, often a close-framed single shot |
| design the image people see before they click the video | thumbnail | the still cover image that decides whether people tap |
| use the popular audio everyone is using right now | trending sound | popular audio many posts reuse, which can boost reach |
| make the ad look like it was shot on a phone by a real customer | UGC style | user-generated content look: filmed on a phone, casual, as if by a real customer |
| i want a higher average watch time so the platform pushes it | watch time | total time viewers spend watching, a signal platforms rank on |

## AI image & video

| You might say | Term | Meaning |
| --- | --- | --- |
| make it vertical, 9:16 for phones | aspect ratio | the shape of the frame, such as 16:9, 9:16, or 1:1 |
| i need character consistency so she looks identical across all the shots | character consistency | keeping one character's look stable across multiple images or shots |
| close up shot of his face as he realizes | close-up | a tight frame on the face or object that shows emotion or detail |
| give it a moody look with a muted color grade | color grade | the overall color treatment applied in post, such as teal and orange or a muted look |
| start close on the door then lift the camera up to reveal the whole street | crane shot | the camera rises or descends on a boom, often revealing the scene |
| slowly dolly in toward her face as the tension builds | dolly-in (push-in) | the camera physically moves toward the subject to build intensity |
| tilt the camera sideways so the frame feels uneasy | Dutch angle | a tilted horizon that makes a frame feel uneasy or off-balance |
| open with a wide shot that shows where the scene takes place | establishing shot | a wide opening shot that shows where the scene takes place |
| do a super close up on her eyes | extreme close-up | a very tight frame on a detail such as an eye or a hand |
| make it look like old analog film with grain and soft glow | film grain and stock | emulating a specific film's texture, color, and halation |
| use this image as the start frame and that one as the end frame | first frame / last frame | start and end images that anchor a generated video's motion |
| bathe it in warm low sun like just before sunset | golden hour | warm, low-angle sunlight shortly after sunrise or before sunset |
| make it look handheld and urgent like a documentary | handheld camera | deliberately shaky, in-the-moment camera movement for realism or urgency |
| film her from above, a high angle, so she looks small and vulnerable | high-angle shot | camera above the subject looking down, making it look small or vulnerable |
| one strong main light and a softer light to fill the shadows | key and fill light | the key is the main light; the fill softens its shadows |
| use leading lines so the road pulls the eye toward the subject | leading lines | lines in the frame that draw the eye toward the subject |
| shoot it like a portrait on an 85mm lens | long lens (85mm portrait) | a longer focal length that compresses space and flatters faces |
| put the camera low, a low angle, so the hero looks powerful | low-angle shot | camera below the subject looking up, making it look powerful or imposing |
| do a match cut from the spinning wheel to a clock with the same shape and motion | match cut | a cut that links two shots through similar shape, motion, or composition |
| keep the motion subtle, only a little movement | motion strength | how much movement the video model adds; low for subtle, high for dynamic |
| add a negative prompt for extra fingers and blurry text | negative prompt | a list of things the generator should avoid, where supported |
| the camera should orbit around the product | orbit shot | the camera circles around the subject |
| pan across the skyline from left to right | pan and tilt | the camera pivots in place: pan turns side to side, tilt moves up and down |
| a thin bright light outlining the edges of the subject from behind | rim light | a backlight that outlines the subject's edge to separate it from the background |
| put the subject off to one side on the thirds grid | rule of thirds | placing the subject along a 3x3 grid's lines or intersections |
| lock the seed so i can change only one word and compare | seed | a number that makes the generator reproduce the same result; fix it to compare changes |
| blur the background so the subject pops with soft bokeh | shallow depth of field | a narrow in-focus zone that blurs the background; bokeh is the blur's quality |
| use this picture as a style reference and match its look | style reference / image reference | an input image the generator uses to match look, composition, or subject |
| camera follows behind her as she walks through the market | tracking shot | the camera moves alongside or behind a moving subject |
| visible beams of light cutting through the haze | volumetric lighting | visible light beams in haze, fog, or dust |
| a 24mm wide angle lens so the room feels big | wide angle lens | a short focal length (about 16-28mm) that widens the view and exaggerates depth |

## Marketing

| You might say | Term | Meaning |
| --- | --- | --- |
| try two headlines and see which one wins | A/B test | show two versions to comparable audiences and keep the one that performs better |
| put the signup box where it is visible before they scroll | above the fold | the part of a page visible without scrolling, where the key message must land |
| structure it as grab attention, build interest, create desire, then ask for the action | AIDA | copy flow: capture Attention, build Interest, create Desire, ask for Action |
| work out which ad brought in each sale | attribution | assigning credit for a sale or signup to the ad, channel or touchpoint that drove it |
| show their life before and after using it, then how we get them there | before-after-bridge (BAB) | show life before, life after, then the product as the bridge between them |
| talk about what it does for them rather than listing what it has | benefit vs feature | a feature is what it has; a benefit is what it does for the customer; lead with benefits |
| too many people leave after one page, what should change | bounce rate | the share of visitors who leave after viewing a single page |
| make the copy sound like us, friendly but not silly | brand voice | the consistent personality of a brand's writing, kept the same across channels |
| calculate how much it costs us to get a customer compared with what they are worth over time | CAC and LTV | cost to acquire a customer versus the revenue that customer brings over their lifetime |
| the button should say start free trial and nothing fancy | call to action (CTA) | the one clear next step a reader is asked to take, usually a button or link |
| write an email to bring back people who cancelled last month | churn win-back | outreach that brings lapsed or cancelled customers back |
| draft a first message to a prospect who has never heard of us | cold outreach | a first message to someone who does not know you, so it needs a reason to reply |
| I want more visitors to sign up without changing the traffic | conversion rate | the share of visitors who complete the goal action, such as signing up or buying |
| make people afraid of missing out on the early price | FOMO (fear of missing out) | pressure to act now because others are benefiting and the chance will pass; use honestly |
| write for people who have never heard of us | funnel stage (TOFU / MOFU / BOFU) | top, middle or bottom of the funnel: unaware, comparing options, or ready to buy |
| the big line at the top should say we save you an hour a day | headline and subhead | the main attention-getting line plus a smaller supporting line beneath it |
| redo the hero section so it shows the product right away | hero section | the large opening block at the top of a page that carries the main message and call to action |
| write down who our ideal customer is before we write any copy | ideal customer profile (ICP) and persona | a description of the best-fit buyer: who they are, what they need, what they care about |
| build the page people land on after clicking the ad | landing page | a standalone page built for one campaign, with one goal and one call to action |
| offer a free checklist in exchange for their email address | lead magnet | a free resource offered in exchange for contact details |
| the ad should match what the landing page says | message match | the ad and the page it leads to repeat the same promise, wording and look |
| a few emails that go out over the first week after someone signs up | nurture sequence (drip campaign) | automated emails sent on a schedule after a trigger to move a lead toward buying |
| list the reasons people hesitate to buy and answer each one on the page | objection handling | answering the reasons a buyer hesitates before they ask |
| we need to position ourselves as the simple alternative | positioning | the place a product claims in buyers' minds relative to the alternatives |
| one sentence that says who it is for and why it is different | positioning statement | one sentence: for whom it is, what it is, and why it is better than the alternative |
| write the little preview text that shows next to the subject in the inbox | preheader | the preview text shown after the subject line in the inbox |
| show the big plan first so the other prices look cheap by comparison | pricing anchor | a higher reference price shown first so the real price feels smaller |
| open by making the problem feel bigger and then show our fix | problem-agitate-solve (PAS) | name the problem, make its cost felt, then present the solution |
| show ads to people who already visited the pricing page | retargeting | showing ads to people who already visited the site or app and did not convert |
| say there are only a few spots left in the cohort | scarcity and urgency | a real limit on stock or time that prompts action; keep it true, fake urgency erodes trust |
| send different messages to different customers depending on what they bought | segmentation | splitting an audience into groups by behavior or traits so each gets a fitting message |
| add a strip of customer logos under the signup box | social proof | evidence that others use and trust it: customer logos, counts, ratings, testimonials |
| I want more people to open the email I am sending | subject line and open rate | the inbox line that decides whether an email is opened, and the share who open it |
| spell out what makes us different from the other scheduling apps | unique selling point (USP) | the one thing this offer does that competitors do not, or do clearly better |
| write the top of the page so people get why they should choose us over the old spreadsheet way | value proposition | the specific reason a customer should choose this product over the alternatives |

## Writing

| You might say | Term | Meaning |
| --- | --- | --- |
| this reads too passive, make it more direct | active voice | a sentence where the subject does the action, instead of the subject receiving it (passive voice) |
| lead with the answer, then give the reasons | BLUF (bottom line up front) | lead with the conclusion or ask, then give the supporting detail |
| cut the fluff from this paragraph | concision (cut filler) | say the same thing in fewer words by cutting filler, repetition and padding |
| fix the grammar and punctuation but keep my wording | copyedit | a pass for grammar, punctuation, spelling and consistency that keeps the author's wording |
| give me big picture feedback on this draft before I polish it | developmental edit | big-picture feedback on structure, argument and what is missing, before any line work |
| I overuse said in the dialogue, vary it | dialogue tags | the he said, she said attributions that show who speaks in dialogue |
| there are too many long dashes in this, cut most of them | em dash | the long dash used for an aside or break in a sentence; overuse reads as a tic |
| this sounds unsure, take out the maybes and perhaps | hedging | qualifiers like maybe, perhaps, might that weaken a claim; keep only the honest ones |
| start with a line that grabs the reader right away | hook (opening) | an opening line that makes the reader want to keep going |
| make the capitalization consistent across the document | house style | one organization's standing choices on spelling, capitalization, numbers and punctuation |
| write it news style with the most important facts first and the details later | inverted pyramid | news structure that puts the most important facts first and details after in descending order |
| give it a strong last line | kicker (closing line) | a final line or paragraph that lands the point and stays with the reader |
| rewrite the first paragraph so it pulls readers into the story | lede | the opening sentence or paragraph of a news or feature piece, built to pull the reader in |
| make the sentences flow better but keep my ideas | line edit | a sentence-by-sentence pass for flow, clarity and word choice that keeps the ideas |
| give the story a beginning, middle and end that builds to a climax | narrative arc | the shape of a story: setup, rising tension, climax, resolution |
| make it sound less like a robot | natural, human tone | wording with plain rhythm and contractions that reads as a person wrote it, not a template |
| add a paragraph that says why the story matters now | nut graf | the paragraph that says what the story is about and why it matters now |
| make an outline for my essay before we write it | outline | a skeleton of headings and key points planned before the full text is written |
| put the comma before the and in lists | Oxford comma | the comma before the final and in a list of three or more |
| the middle of the story drags, speed it up | pacing | how fast the story moves: when scenes speed up, slow down or linger |
| make the bullets all start the same kind of word | parallel structure | list items or clauses built in the same grammatical form so they read evenly |
| rewrite this in plain language, no jargon | plain language | clear everyday wording with no jargon, short sentences and the point up front |
| rewrite this scene in first person | point of view | who is telling it: first person (I), second person (you) or third person (he, she, they) |
| just fix the typos in this and leave everything else | proofread | a last pass that fixes only typos, spelling and punctuation slips, with no rewording |
| check the reading level of this page | readability (reading level) | how easily the intended reader can read the text, often measured as a grade level |
| instead of saying she was nervous, show it through what she does | show, don't tell | convey feeling or fact through concrete detail and action instead of stating it outright |
| follow AP style for numbers and titles | style guide | a set of writing rules such as AP, Chicago or a company's own, applied consistently |
| it keeps jumping between past and present tense, fix it | tense consistency | keeping all narration in one tense, past or present, unless a shift is deliberate |
| boil down what my essay argues into one sentence | thesis statement | one sentence stating the central claim the whole piece argues for |
| find the through-line that ties the whole speech together | through-line | the single idea that connects every part of a piece |
| add a tldr at the top for people who will not read all of it | TL;DR / executive summary | a short summary placed first so a busy reader gets the gist in seconds |
| make the first sentence of each paragraph say what the paragraph is about | topic sentence | a paragraph's first sentence, stating the one point the paragraph will develop |
| link the paragraphs together so it reads smoothly | transition | connective wording that links one paragraph or section to the next so the piece flows |
| keep my voice but make it more serious for this one | voice vs tone | voice is the writer's constant personality; tone is the mood adjusted to the moment |

## Add a term

Terms live in one JSON file per field. See [apps/desktop/crates/jargon-compose/vocabulary/README.md](../apps/desktop/crates/jargon-compose/vocabulary/README.md) for the format, then run `bun run vocabulary:doc` in `apps/desktop` to regenerate this page.
