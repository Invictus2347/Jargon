//! Decides, for every key event the native tap sees, whether it belongs to a
//! shortcut Carbon cannot express, and whether the event passes, is swallowed,
//! or (only for the first key of a two-key chord) is held back briefly.
//!
//! Typing is never swallowed and never noticeably delayed:
//! - modifier events always pass;
//! - a key passes untouched unless it completes a shortcut;
//! - the first key of a two-key chord (J of J+K) is held only while nothing
//!   else is down, and for at most [`PAIR_WINDOW`]. The next event of any kind
//!   (its own release, another key, a modifier) or the window ending replays it
//!   first, in order, so typing "jo" delivers j then o with no loss. Only K
//!   going down inside the window, while J is still held, turns both into the
//!   chord.
//!
//! Holding briefly was chosen over passing J through and retracting it with a
//! synthetic Delete: a retraction is wrong wherever J is not text (vim, games,
//! Gmail's J shortcut, a terminal) and visibly flickers in text fields. The
//! hold costs at most 50 ms on that one key, and only when the user pauses
//! right after typing it, because the next keystroke flushes it at once.
//!
//! No OS calls: the native tap feeds events in and applies the verdict.
use crate::chord::{self, Edge, TYPED_WINDOW};
use crate::keys::{self, Combo, Held};
use std::time::{Duration, Instant};

/// How long the first key of a two-key chord may wait for the second. The
/// QMK "combo term" default: short enough that ordinary rollover typing
/// (consecutive keys 80 ms+ apart) never forms a chord.
pub const PAIR_WINDOW: Duration = Duration::from_millis(50);
/// Lost events are reconciled against the hardware only after this much quiet,
/// so an event still in flight is never second-guessed.
pub const RESYNC_QUIET: Duration = Duration::from_millis(200);

/// What the native tap does with the event it just reported. Whatever the
/// verdict (except [`Verdict::DropHeld`]), a key the tap is still holding, and
/// then any keys in [`Outcome::replay`], are replayed first, so nothing typed
/// is ever lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Verdict {
    Pass = 0,
    Swallow = 1,
    /// Keep this key back (it may start a two-key chord).
    Hold = 2,
    /// The held key and this one formed a chord: drop both.
    DropHeld = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: Verdict,
    /// (binding slot, edge) produced by this event.
    pub edges: Vec<(usize, Edge)>,
    /// Swallowed key presses to type now, in order, before this event: the
    /// two keys of a chord that turned out to be typing.
    pub replay: Vec<u16>,
}
impl Outcome {
    fn new(verdict: Verdict) -> Self {
        Self {
            verdict,
            edges: vec![],
            replay: vec![],
        }
    }
    /// The native encoding: verdict in the low byte, then up to two replay key
    /// codes, each stored as code + 1 so that key code 0 (A) is not "none".
    pub fn code(&self) -> i32 {
        self.replay
            .iter()
            .take(2)
            .enumerate()
            .fold(self.verdict as i32, |acc, (i, key)| {
                acc | ((i32::from(*key) + 1) << (8 * (i + 1)))
            })
    }
}

#[derive(Debug, Clone)]
enum Kind {
    Modifiers(chord::Machine),
    /// Modifiers plus one key: the key goes down while exactly these are held.
    ModKey(u16),
    /// Two ordinary keys within the window.
    Pair(u16, u16),
}

#[derive(Debug, Clone)]
struct Binding {
    slot: usize,
    combo: Combo,
    kind: Kind,
}

#[derive(Debug, Clone)]
struct Active {
    slot: usize,
    keys: Vec<u16>,
    since: Instant,
    pair: bool,
    cancelled: bool,
}

/// Bit set over macOS virtual key codes (all below 128).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Keys(u128);
impl Keys {
    fn has(self, code: u16) -> bool {
        code < 128 && self.0 & (1 << code) != 0
    }
    fn add(&mut self, code: u16) {
        if code < 128 {
            self.0 |= 1 << code;
        }
    }
    fn remove(&mut self, code: u16) {
        if code < 128 {
            self.0 &= !(1 << code);
        }
    }
    fn is_empty(self) -> bool {
        self.0 == 0
    }
    fn codes(self) -> impl Iterator<Item = u16> {
        (0..128u16).filter(move |code| self.has(*code))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Matcher {
    bindings: Vec<Binding>,
    held: Held,
    /// Ordinary keys that passed through and are still down.
    down: Keys,
    /// Keys whose press was swallowed: their repeats and release are too.
    swallowed: Keys,
    pending: Option<(u16, Instant)>,
    active: Vec<Active>,
    last_event: Option<Instant>,
}

impl Matcher {
    /// Replace the bindings (slot, combo). Combos Carbon can express belong
    /// to Carbon and are not passed here.
    pub fn configure(&mut self, bindings: Vec<(usize, Combo)>) {
        *self = Matcher {
            bindings: bindings
                .into_iter()
                .map(|(slot, combo)| {
                    let kind = match combo.keys.as_slice() {
                        [] => Kind::Modifiers(chord::Machine::new(combo.mods)),
                        [key] => Kind::ModKey(*key),
                        [a, b, ..] => Kind::Pair(*a, *b),
                    };
                    Binding { slot, combo, kind }
                })
                .collect(),
            ..Matcher::default()
        };
    }

    /// Forget all key state (capture, privacy reset, a re-enabled tap).
    pub fn reset(&mut self) {
        let bindings = std::mem::take(&mut self.bindings);
        *self = Matcher {
            bindings,
            ..Matcher::default()
        };
        for binding in &mut self.bindings {
            if let Kind::Modifiers(machine) = &mut binding.kind {
                machine.reset();
            }
        }
    }

    /// Whether a shortcut in `slot` is currently held down.
    #[cfg(test)]
    pub fn is_held(&self, slot: usize) -> bool {
        self.active.iter().any(|a| a.slot == slot)
            || self
                .bindings
                .iter()
                .any(|b| b.slot == slot && matches!(&b.kind, Kind::Modifiers(m) if m.is_held()))
    }

    /// End every shortcut that is down (a paused tap, a revoked permission):
    /// each one not already cancelled is released, so a hold-to-talk never
    /// stays latched. Then forget all key state.
    pub fn release_all(&mut self) -> Vec<(usize, Edge)> {
        let mut edges: Vec<(usize, Edge)> = self
            .active
            .iter()
            .filter(|a| !a.cancelled)
            .map(|a| (a.slot, Edge::Released))
            .collect();
        for binding in &mut self.bindings {
            if let Kind::Modifiers(machine) = &mut binding.kind {
                if let Some(edge) = machine.release() {
                    edges.push((binding.slot, edge));
                }
            }
        }
        self.reset();
        edges
    }

    /// Caps Lock sends no release event. Every event carries the hardware
    /// state of the key ([`keys::CAPS_DOWN_FLAG`]), so a Caps Lock that is no
    /// longer down stops counting as held at once, not after a quiet spell.
    fn sync_caps(&mut self, flags: u64, now: Instant, edges: &mut Vec<(usize, Edge)>) {
        if self.held.contains(keys::CAPS_KEY) && flags & keys::CAPS_DOWN_FLAG == 0 {
            self.held = self.held.with(keys::CAPS_KEY, false);
            self.modifiers_changed(now, edges);
        }
    }

    /// Anything the hardware might have released without telling us.
    pub fn has_state(&self) -> bool {
        !self.held.is_empty() || !self.down.is_empty() || !self.swallowed.is_empty()
    }

    fn flush_pending(&mut self) {
        if let Some((key, _)) = self.pending.take() {
            self.down.add(key);
        }
    }

    /// A modifier key changed (flags-changed event). Never swallowed.
    pub fn flags(&mut self, code: u16, flags: u64, now: Instant) -> Outcome {
        self.last_event = Some(now);
        self.flush_pending();
        if let Some(down) = keys::modifier_down(code, flags) {
            self.held = self.held.with(code, down);
        }
        let mut out = Outcome::new(Verdict::Pass);
        if code != keys::CAPS_KEY
            && self.held.contains(keys::CAPS_KEY)
            && flags & keys::CAPS_DOWN_FLAG == 0
        {
            self.held = self.held.with(keys::CAPS_KEY, false);
        }
        self.modifiers_changed(now, &mut out.edges);
        out
    }

    fn modifiers_changed(&mut self, now: Instant, edges: &mut Vec<(usize, Edge)>) {
        let held = self.held;
        for binding in &mut self.bindings {
            if let Kind::Modifiers(machine) = &mut binding.kind {
                if let Some(edge) = machine.flags(held, now) {
                    edges.push((binding.slot, edge));
                }
            }
        }
    }

    /// A key went down; `flags` are the event's flags (with the Caps Lock key state).
    pub fn key_down(&mut self, code: u16, flags: u64, repeat: bool, now: Instant) -> Outcome {
        let mut edges = vec![];
        self.sync_caps(flags, now, &mut edges);
        let mut out = self.key_down_inner(code, repeat, now);
        edges.append(&mut out.edges);
        out.edges = edges;
        out
    }

    fn key_down_inner(&mut self, code: u16, repeat: bool, now: Instant) -> Outcome {
        self.last_event = Some(now);
        if keys::modifier_slot(code).is_some() {
            return Outcome::new(Verdict::Pass);
        }
        if self.swallowed.has(code) {
            return Outcome::new(Verdict::Swallow);
        }
        if repeat {
            self.flush_pending();
            return Outcome::new(Verdict::Pass);
        }
        if let Some((first, since)) = self.pending.take() {
            let in_time = now.saturating_duration_since(since) <= PAIR_WINDOW;
            let pair = self.bindings.iter().find_map(|b| match b.kind {
                Kind::Pair(a, c) if (a, c) == (first, code) || (c, a) == (first, code) => {
                    Some(b.slot)
                }
                _ => None,
            });
            if let (true, true, Some(slot)) = (in_time, self.held.is_empty(), pair) {
                self.swallowed.add(first);
                self.swallowed.add(code);
                self.active.push(Active {
                    slot,
                    keys: vec![first, code],
                    since: now,
                    pair: true,
                    cancelled: false,
                });
                return Outcome {
                    verdict: Verdict::DropHeld,
                    edges: vec![(slot, Edge::Pressed)],
                    replay: vec![],
                };
            }
            // Not a chord: the held key is replayed first, then this one.
            self.down.add(first);
        }
        let mut out = Outcome::new(Verdict::Pass);
        for binding in &mut self.bindings {
            if let Kind::Modifiers(machine) = &mut binding.kind {
                if let Some(edge) = machine.key_down(now) {
                    out.edges.push((binding.slot, edge));
                }
            }
        }
        // A key right after a two-key chord means the user was typing: the
        // dictation is abandoned and the two keys are typed after all, in
        // order, before this one. Their releases then pass normally.
        let mut typed = vec![];
        self.active.retain(|active| {
            let typing = active.pair
                && !active.cancelled
                && now.saturating_duration_since(active.since) <= TYPED_WINDOW;
            if typing {
                out.edges.push((active.slot, Edge::Cancelled));
                typed.extend(active.keys.iter().copied());
            }
            !typing
        });
        for key in &typed {
            self.swallowed.remove(*key);
            self.down.add(*key);
        }
        out.replay = typed;
        let held = self.held;
        if !held.is_empty() {
            if let Some(slot) = self.bindings.iter().find_map(|b| match b.kind {
                Kind::ModKey(key) if key == code && keys::mods_match(&b.combo.mods, held) => {
                    Some(b.slot)
                }
                _ => None,
            }) {
                self.swallowed.add(code);
                self.active.push(Active {
                    slot,
                    keys: vec![code],
                    since: now,
                    pair: false,
                    cancelled: false,
                });
                out.edges.push((slot, Edge::Pressed));
                out.verdict = Verdict::Swallow;
                return out;
            }
        }
        let candidate = held.is_empty()
            && self.down.is_empty()
            && self.swallowed.is_empty()
            && self.active.is_empty()
            && self
                .bindings
                .iter()
                .any(|b| matches!(b.kind, Kind::Pair(a, c) if a == code || c == code));
        if candidate {
            self.pending = Some((code, now));
            out.verdict = Verdict::Hold;
            return out;
        }
        self.down.add(code);
        out
    }

    pub fn key_up(&mut self, code: u16, flags: u64, now: Instant) -> Outcome {
        let mut edges = vec![];
        self.sync_caps(flags, now, &mut edges);
        let mut out = self.key_up_inner(code, now);
        edges.append(&mut out.edges);
        out.edges = edges;
        out
    }

    fn key_up_inner(&mut self, code: u16, now: Instant) -> Outcome {
        self.last_event = Some(now);
        if keys::modifier_slot(code).is_some() {
            return Outcome::new(Verdict::Pass);
        }
        if let Some((first, _)) = self.pending.take() {
            // A quick tap of the first key: replay its press, then this release.
            if first != code {
                self.down.add(first);
            }
        }
        if self.swallowed.has(code) {
            self.swallowed.remove(code);
            let mut out = Outcome::new(Verdict::Swallow);
            self.release(code, &mut out.edges);
            return out;
        }
        self.down.remove(code);
        Outcome::new(Verdict::Pass)
    }

    fn release(&mut self, code: u16, edges: &mut Vec<(usize, Edge)>) {
        self.active.retain(|active| {
            if !active.keys.contains(&code) {
                return true;
            }
            if !active.cancelled {
                edges.push((active.slot, Edge::Released));
            }
            false
        });
    }

    /// The native timer for a held key fired: it is typed, not a chord.
    pub fn expire(&mut self, now: Instant) {
        self.last_event = Some(now);
        self.flush_pending();
    }

    /// Reconcile with the hardware after a quiet spell: a release the tap
    /// missed (it was disabled, or Caps Lock reports no release) cannot leave
    /// a shortcut latched or a key counted as down.
    pub fn resync(&mut self, is_down: impl Fn(u16) -> bool, now: Instant) -> Vec<(usize, Edge)> {
        let mut edges = vec![];
        if self
            .last_event
            .is_some_and(|at| now.saturating_duration_since(at) < RESYNC_QUIET)
        {
            return edges;
        }
        let stale: Vec<u16> = self.held.codes().filter(|code| !is_down(*code)).collect();
        if !stale.is_empty() {
            for code in stale {
                self.held = self.held.with(code, false);
            }
            self.modifiers_changed(now, &mut edges);
        }
        for code in self
            .down
            .codes()
            .filter(|code| !is_down(*code))
            .collect::<Vec<_>>()
        {
            self.down.remove(code);
        }
        for code in self
            .swallowed
            .codes()
            .filter(|code| !is_down(*code))
            .collect::<Vec<_>>()
        {
            self.swallowed.remove(code);
            self.release(code, &mut edges);
        }
        edges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const J: u16 = 38;
    const K: u16 = 40;
    const L: u16 = 37;
    const O: u16 = 31;
    const SEMI: u16 = 41;
    const QUOTE: u16 = 39;
    const R_CMD: u16 = 54;
    const R_ALT: u16 = 61;
    const L_ALT: u16 = 58;
    const FN: u16 = 63;
    const CAPS: u16 = 57;
    const F_RCMD: u64 = 0x10;
    const F_RALT: u64 = 0x40;
    const F_LALT: u64 = 0x20;
    const F_FN: u64 = 0x0080_0000;

    fn matcher(bindings: &[(usize, &str)]) -> Matcher {
        let mut m = Matcher::default();
        m.configure(
            bindings
                .iter()
                .map(|(slot, value)| (*slot, keys::parse(value).unwrap()))
                .collect(),
        );
        m
    }
    fn at(ms: u64, base: Instant) -> Instant {
        base + Duration::from_millis(ms)
    }
    fn pass() -> Outcome {
        Outcome::new(Verdict::Pass)
    }
    fn edge(verdict: Verdict, slot: usize, edge: Edge) -> Outcome {
        Outcome {
            verdict,
            edges: vec![(slot, edge)],
            replay: vec![],
        }
    }

    #[test]
    fn two_ordinary_keys_inside_the_window_form_the_chord() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K")]);
        assert_eq!(m.key_down(J, 0, false, t).verdict, Verdict::Hold);
        assert_eq!(
            m.key_down(K, 0, false, at(30, t)),
            edge(Verdict::DropHeld, 0, Edge::Pressed)
        );
        assert!(m.is_held(0));
        // Repeats and releases of both chord keys never reach the app.
        assert_eq!(m.key_down(K, 0, true, at(400, t)).verdict, Verdict::Swallow);
        assert_eq!(
            m.key_up(J, 0, at(900, t)),
            edge(Verdict::Swallow, 0, Edge::Released)
        );
        assert_eq!(m.key_up(K, 0, at(910, t)), Outcome::new(Verdict::Swallow));
        assert!(!m.is_held(0));
        // Order does not matter, and punctuation pairs work the same way.
        let mut m = matcher(&[(2, "Semicolon+Quote")]);
        assert_eq!(m.key_down(QUOTE, 0, false, t).verdict, Verdict::Hold);
        assert_eq!(
            m.key_down(SEMI, 0, false, at(10, t)),
            edge(Verdict::DropHeld, 2, Edge::Pressed)
        );
    }

    #[test]
    fn typing_passes_through_and_is_never_lost() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K")]);
        // "jo": j is held only until o arrives, then both are typed in order.
        assert_eq!(m.key_down(J, 0, false, t).verdict, Verdict::Hold);
        assert_eq!(m.key_down(O, 0, false, at(20, t)), pass());
        assert_eq!(m.key_up(J, 0, at(60, t)), pass());
        assert_eq!(m.key_up(O, 0, at(90, t)), pass());
        // A tap of j alone: its release replays it at once.
        assert_eq!(m.key_down(J, 0, false, at(200, t)).verdict, Verdict::Hold);
        assert_eq!(m.key_up(J, 0, at(240, t)), pass());
        // "jk" typed at normal speed: k arrives after the window.
        assert_eq!(m.key_down(J, 0, false, at(300, t)).verdict, Verdict::Hold);
        m.expire(at(350, t));
        assert_eq!(m.key_down(K, 0, false, at(380, t)), pass());
        assert_eq!(m.key_up(J, 0, at(390, t)), pass());
        assert_eq!(m.key_up(K, 0, at(420, t)), pass());
        // Rollover: j pressed while a previous letter is still down is typed at once.
        assert_eq!(m.key_down(O, 0, false, at(500, t)), pass());
        assert_eq!(m.key_down(J, 0, false, at(520, t)), pass());
        assert_eq!(m.key_down(K, 0, false, at(530, t)), pass());
        // Keys that are in no shortcut are never held.
        let mut m = matcher(&[(0, "J+K")]);
        assert_eq!(m.key_down(L, 0, false, t), pass());
        assert_eq!(m.key_up(L, 0, at(10, t)), pass());
        // With a modifier down it is an ordinary shortcut such as Command+J.
        assert_eq!(m.flags(R_CMD, F_RCMD, at(20, t)), pass());
        assert_eq!(m.key_down(J, 0, false, at(30, t)), pass());
        assert_eq!(m.key_down(K, 0, false, at(40, t)), pass());
    }

    #[test]
    fn a_modifier_change_replays_the_held_key_first() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K")]);
        assert_eq!(m.key_down(J, 0, false, t).verdict, Verdict::Hold);
        // Shift after j: j is typed, the chord is off.
        assert_eq!(m.flags(56, 0x02, at(10, t)), pass());
        assert_eq!(m.key_down(K, 0, false, at(20, t)), pass());
    }

    #[test]
    fn a_key_right_after_a_two_key_chord_cancels_it() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K")]);
        m.key_down(J, 0, false, t);
        m.key_down(K, 0, false, at(10, t));
        // "jkl" typed fast: dictation is abandoned and j, k are typed before l.
        let typed = m.key_down(L, 0, false, at(60, t));
        assert_eq!(typed.edges, vec![(0, Edge::Cancelled)]);
        assert_eq!(typed.replay, vec![J, K]);
        assert_eq!(typed.verdict, Verdict::Pass);
        assert_eq!(typed.code(), (J as i32 + 1) << 8 | (K as i32 + 1) << 16);
        // Their releases now reach the app, and no release edge follows.
        assert_eq!(m.key_up(J, 0, at(100, t)), pass());
        assert_eq!(m.key_up(K, 0, at(110, t)), pass());
        assert!(!m.is_held(0));
        // After the typing window the chord stands and later keys just pass.
        m.key_up(L, 0, at(120, t));
        m.key_down(J, 0, false, at(500, t));
        m.key_down(K, 0, false, at(510, t));
        assert_eq!(m.key_down(L, 0, false, at(800, t)), pass());
        assert!(m.is_held(0));
    }

    #[test]
    fn caps_lock_released_without_an_event_is_noticed_on_the_next_key() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "CapsLock+J")]);
        // Caps toggled on and let go (no release event), then "HELLO JOHN" typed
        // straight away: the hardware state on each key says Caps is up.
        m.flags(CAPS, keys::CAPS_DOWN_FLAG, t);
        assert_eq!(m.key_down(O, 0, false, at(40, t)), pass());
        assert_eq!(m.key_up(O, 0, at(60, t)), pass());
        assert_eq!(m.key_down(J, 0, false, at(80, t)), pass(), "J is typed");
        assert_eq!(m.key_up(J, 0, at(90, t)), pass());
        // Caps really held: J is the shortcut.
        m.flags(CAPS, keys::CAPS_DOWN_FLAG, at(200, t));
        assert_eq!(
            m.key_down(J, keys::CAPS_DOWN_FLAG, false, at(220, t)),
            edge(Verdict::Swallow, 0, Edge::Pressed)
        );
        // A modifier chord with Caps releases as soon as an event shows it up.
        let mut m = matcher(&[(0, "CapsLock+Shift")]);
        m.flags(CAPS, keys::CAPS_DOWN_FLAG, t);
        m.flags(56, 0x02 | keys::CAPS_DOWN_FLAG, at(10, t));
        assert_eq!(m.flags(56, 0, at(30, t)).edges, vec![(0, Edge::Released)]);
    }

    #[test]
    fn a_paused_tap_releases_every_held_shortcut() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K"), (1, "RightAlt+RightSuper")]);
        m.key_down(J, 0, false, t);
        m.key_down(K, 0, false, at(10, t));
        m.flags(R_ALT, F_RALT, at(20, t));
        m.flags(R_CMD, F_RALT | F_RCMD, at(30, t));
        let mut edges = m.release_all();
        edges.sort_unstable_by_key(|e| e.0);
        assert_eq!(edges, vec![(0, Edge::Released), (1, Edge::Released)]);
        assert!(!m.is_held(0) && !m.is_held(1) && !m.has_state());
    }

    #[test]
    fn modifier_plus_key_with_fn_or_a_side_swallows_only_that_key() {
        let t = Instant::now();
        let mut m = matcher(&[(1, "Fn+J"), (3, "RightSuper+K")]);
        assert_eq!(m.flags(FN, F_FN, t), pass());
        assert_eq!(
            m.key_down(J, 0, false, at(10, t)),
            edge(Verdict::Swallow, 1, Edge::Pressed)
        );
        assert_eq!(m.key_down(J, 0, true, at(500, t)).verdict, Verdict::Swallow);
        assert_eq!(
            m.key_up(J, 0, at(800, t)),
            edge(Verdict::Swallow, 1, Edge::Released)
        );
        // fn + another key is not a shortcut and passes.
        assert_eq!(m.key_down(L, 0, false, at(900, t)), pass());
        assert_eq!(m.key_up(L, 0, at(910, t)), pass());
        assert_eq!(m.flags(FN, 0, at(920, t)), pass());
        // Left Command + K is the app's own shortcut, not ours.
        assert_eq!(m.flags(55, 0x08, at(1000, t)), pass());
        assert_eq!(m.key_down(K, 0, false, at(1010, t)), pass());
        assert_eq!(m.key_up(K, 0, at(1020, t)), pass());
        assert_eq!(m.flags(55, 0, at(1030, t)), pass());
        assert_eq!(m.flags(R_CMD, F_RCMD, at(1100, t)), pass());
        assert_eq!(
            m.key_down(K, 0, false, at(1110, t)),
            edge(Verdict::Swallow, 3, Edge::Pressed)
        );
    }

    #[test]
    fn two_modifiers_with_sides_fn_or_caps_lock_never_swallow() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "RightAlt+RightSuper")]);
        assert_eq!(m.flags(R_ALT, F_RALT, t), pass());
        assert_eq!(
            m.flags(R_CMD, F_RALT | F_RCMD, at(20, t)),
            edge(Verdict::Pass, 0, Edge::Pressed)
        );
        assert_eq!(
            m.flags(R_CMD, F_RALT, at(700, t)),
            edge(Verdict::Pass, 0, Edge::Released)
        );
        // The left keys are a different chord.
        let mut m = matcher(&[(0, "RightAlt+RightSuper")]);
        assert_eq!(m.flags(L_ALT, F_LALT, t), pass());
        assert_eq!(m.flags(R_CMD, F_LALT | F_RCMD, at(10, t)), pass());

        let mut m = matcher(&[(0, "Fn+Control")]);
        m.flags(FN, F_FN, t);
        assert_eq!(
            m.flags(59, F_FN | 0x01, at(10, t)),
            edge(Verdict::Pass, 0, Edge::Pressed)
        );

        let mut m = matcher(&[(0, "CapsLock+Shift")]);
        m.flags(CAPS, keys::CAPS_DOWN_FLAG, t);
        assert_eq!(
            m.flags(56, 0x02 | keys::CAPS_DOWN_FLAG, at(10, t)),
            edge(Verdict::Pass, 0, Edge::Pressed)
        );
        // Caps Lock reports no release; the hardware resync ends the hold.
        assert!(
            m.resync(|code| code == 56, at(100, t)).is_empty(),
            "still busy"
        );
        assert_eq!(
            m.resync(|code| code == 56, at(400, t)),
            vec![(0, Edge::Released)]
        );
    }

    #[test]
    fn the_typed_shortcut_guard_still_cancels_modifier_chords() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "Alt+Super")]);
        m.flags(L_ALT, F_LALT, t);
        assert_eq!(
            m.flags(55, F_LALT | 0x08, at(10, t)).edges,
            vec![(0, Edge::Pressed)]
        );
        // Option+Command+C: C passes to the app and dictation is abandoned.
        assert_eq!(
            m.key_down(8, 0, false, at(60, t)),
            edge(Verdict::Pass, 0, Edge::Cancelled)
        );
    }

    #[test]
    fn a_missed_release_is_recovered_from_the_hardware() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K"), (1, "Fn+L")]);
        m.key_down(J, 0, false, t);
        m.key_down(K, 0, false, at(10, t));
        assert_eq!(m.resync(|_| false, at(500, t)), vec![(0, Edge::Released)]);
        assert!(!m.has_state());
        // A key stuck "down" would block every future chord; resync clears it.
        m.key_down(O, 0, false, at(600, t));
        m.resync(|_| false, at(1000, t));
        assert_eq!(m.key_down(J, 0, false, at(1100, t)).verdict, Verdict::Hold);
    }

    #[test]
    fn reset_forgets_everything_but_the_bindings() {
        let t = Instant::now();
        let mut m = matcher(&[(0, "J+K")]);
        m.key_down(J, 0, false, t);
        m.key_down(K, 0, false, at(10, t));
        m.reset();
        assert!(!m.is_held(0) && !m.has_state());
        assert_eq!(m.key_down(J, 0, false, at(20, t)).verdict, Verdict::Hold);
    }
}
