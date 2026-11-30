//! Modifier-only shortcuts ("Alt+Super", "RightAlt+RightSuper", "Fn+Control"),
//! held together with no other key. Carbon hotkeys cannot express these, so the
//! native key tap reports which modifier keys are held and this pure state
//! machine decides when the chord is pressed, released, or abandoned because
//! the user was really typing a shortcut such as Option+Command+C. No OS calls.
use crate::keys::{self, Held, FAMILIES};
use std::time::{Duration, Instant};

/// A non-modifier key this soon after the chord completes means the user was
/// typing a shortcut, not asking to dictate.
pub const TYPED_WINDOW: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// The held keys just became exactly the shortcut.
    Pressed,
    /// The shortcut stopped matching after having been pressed.
    Released,
    /// A key went down right after the press: not a dictation request.
    Cancelled,
}

#[derive(Debug, Clone, Copy)]
struct Press {
    since: Instant,
    cancelled: bool,
}

#[derive(Debug, Clone)]
pub struct Machine {
    target: [u8; FAMILIES],
    held: Held,
    /// False once something other than the chord was in play (an extra
    /// modifier, or a typed key) and until every modifier is released, so
    /// stepping down from Option+Command+Shift to Option+Command or finishing
    /// Option+C then adding Command never starts dictation.
    armed: bool,
    press: Option<Press>,
}

impl Machine {
    pub fn new(target: [u8; FAMILIES]) -> Self {
        Self {
            target,
            held: Held::default(),
            armed: true,
            press: None,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.target);
    }

    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.press.is_some()
    }

    /// The set of held modifier keys changed.
    pub fn flags(&mut self, held: Held, now: Instant) -> Option<Edge> {
        self.held = held;
        let matches = keys::mods_match(&self.target, held);
        if held.is_empty() {
            self.armed = true;
        } else if keys::mods_extra(&self.target, held) {
            self.armed = false;
        }
        if let Some(press) = self.press {
            if matches {
                return None;
            }
            self.press = None;
            return (!press.cancelled).then_some(Edge::Released);
        }
        if matches && self.armed {
            self.press = Some(Press {
                since: now,
                cancelled: false,
            });
            return Some(Edge::Pressed);
        }
        None
    }

    /// End a press without a modifier change (the tap stopped watching).
    pub fn release(&mut self) -> Option<Edge> {
        let press = self.press.take()?;
        (!press.cancelled).then_some(Edge::Released)
    }

    /// A non-modifier key went down.
    pub fn key_down(&mut self, now: Instant) -> Option<Edge> {
        match &mut self.press {
            Some(press)
                if !press.cancelled
                    && now.saturating_duration_since(press.since) <= TYPED_WINDOW =>
            {
                press.cancelled = true;
                Some(Edge::Cancelled)
            }
            Some(_) => None,
            None => {
                if !self.held.is_empty() {
                    self.armed = false;
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{ALT, SHIFT, SUPER};

    fn target(value: &str) -> [u8; FAMILIES] {
        keys::parse(value).unwrap().mods
    }
    fn held(patterns: &[(usize, u8)]) -> Held {
        Held::of(patterns)
    }
    const OPT: &[(usize, u8)] = &[(ALT, 1)];
    const OPT_CMD: &[(usize, u8)] = &[(ALT, 1), (SUPER, 1)];
    const OPT_CMD_SHIFT: &[(usize, u8)] = &[(ALT, 1), (SUPER, 1), (SHIFT, 1)];

    fn at(ms: u64, base: Instant) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn exact_match_presses_and_leaving_it_releases() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        assert_eq!(
            m.flags(held(OPT), t),
            None,
            "one modifier is not the chord yet"
        );
        assert_eq!(m.flags(held(OPT_CMD), at(30, t)), Some(Edge::Pressed));
        assert!(m.is_held());
        assert_eq!(
            m.flags(held(OPT_CMD), at(40, t)),
            None,
            "no duplicate press"
        );
        // Either side satisfies a generic modifier, as it always has.
        assert_eq!(m.flags(held(&[(ALT, 3), (SUPER, 1)]), at(50, t)), None);
        assert_eq!(m.flags(held(OPT), at(900, t)), Some(Edge::Released));
        assert!(!m.is_held());
        assert_eq!(m.flags(Held::default(), at(910, t)), None);
    }

    #[test]
    fn an_extra_modifier_is_not_the_chord() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        assert_eq!(m.flags(held(OPT_CMD_SHIFT), t), None);
        // Stepping down from a wider chord must not start dictation.
        assert_eq!(m.flags(held(OPT_CMD), at(20, t)), None);
        assert_eq!(m.flags(Held::default(), at(40, t)), None);
        assert_eq!(m.flags(held(OPT_CMD), at(60, t)), Some(Edge::Pressed));
    }

    #[test]
    fn adding_a_modifier_while_held_releases() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        m.flags(held(OPT_CMD), t);
        assert_eq!(
            m.flags(held(OPT_CMD_SHIFT), at(500, t)),
            Some(Edge::Released)
        );
        assert_eq!(
            m.flags(held(OPT_CMD), at(520, t)),
            None,
            "stepping back is not a press"
        );
    }

    #[test]
    fn a_key_right_after_the_press_cancels_without_a_release() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        assert_eq!(m.flags(held(OPT_CMD), t), Some(Edge::Pressed));
        // Option+Command+C: the user wanted the shortcut, not dictation.
        assert_eq!(m.key_down(at(60, t)), Some(Edge::Cancelled));
        assert_eq!(m.key_down(at(80, t)), None);
        assert_eq!(
            m.flags(Held::default(), at(200, t)),
            None,
            "release of a cancelled chord is silent"
        );
        assert_eq!(m.flags(held(OPT_CMD), at(300, t)), Some(Edge::Pressed));
    }

    #[test]
    fn a_key_after_the_window_is_ignored_while_dictating() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        m.flags(held(OPT_CMD), t);
        assert_eq!(m.key_down(at(151, t)), None);
        assert_eq!(m.flags(Held::default(), at(1000, t)), Some(Edge::Released));
    }

    #[test]
    fn a_key_typed_before_the_chord_completes_disarms_it() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        m.flags(held(OPT), t);
        assert_eq!(m.key_down(at(10, t)), None); // Option+C
        assert_eq!(m.flags(held(OPT_CMD), at(20, t)), None);
        assert_eq!(m.flags(Held::default(), at(40, t)), None);
        assert_eq!(m.flags(held(OPT_CMD), at(60, t)), Some(Edge::Pressed));
    }

    #[test]
    fn a_bare_key_with_no_modifiers_changes_nothing() {
        let t = Instant::now();
        let mut m = Machine::new(target("Alt+Super"));
        assert_eq!(m.key_down(t), None);
        assert_eq!(m.flags(held(OPT_CMD), at(10, t)), Some(Edge::Pressed));
    }

    #[test]
    fn sided_chords_need_exactly_their_sides() {
        let t = Instant::now();
        let mut m = Machine::new(target("RightAlt+RightSuper"));
        // Left Option + Left Command is an ordinary shortcut, not this chord.
        assert_eq!(m.flags(held(OPT_CMD), t), None);
        assert_eq!(m.flags(Held::default(), at(10, t)), None);
        assert_eq!(m.flags(held(&[(ALT, 2)]), at(20, t)), None);
        assert_eq!(
            m.flags(held(&[(ALT, 2), (SUPER, 2)]), at(30, t)),
            Some(Edge::Pressed)
        );
        // Adding the left Command too is an extra key.
        assert_eq!(
            m.flags(held(&[(ALT, 2), (SUPER, 3)]), at(40, t)),
            Some(Edge::Released)
        );
    }

    #[test]
    fn both_sides_of_one_family_and_fn_and_caps_lock_chords() {
        let t = Instant::now();
        let mut both = Machine::new(target("LeftSuper+RightSuper"));
        assert_eq!(both.flags(held(&[(SUPER, 1)]), t), None);
        assert_eq!(
            both.flags(held(&[(SUPER, 3)]), at(10, t)),
            Some(Edge::Pressed)
        );
        let mut fn_ctrl = Machine::new(target("Fn+Control"));
        assert_eq!(
            fn_ctrl.flags(held(&[(keys::FN, 1), (keys::CONTROL, 2)]), t),
            Some(Edge::Pressed)
        );
        let mut caps = Machine::new(target("CapsLock+Shift"));
        assert_eq!(
            caps.flags(held(&[(keys::CAPS, 1), (SHIFT, 1)]), t),
            Some(Edge::Pressed)
        );
    }
}
