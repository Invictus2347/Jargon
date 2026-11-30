//! External dictation trigger: `jargon://dictation/{toggle,start,stop}`.
//!
//! Any local app or web page can open a custom URL scheme, so this is opt-in
//! (`Preferences.external_trigger`, default off), strictly parsed, and
//! debounced. A URL selects a verb and nothing else: it never influences the
//! insertion target, provider, mode or text. Only the verb is ever logged.
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Toggle,
    Start,
    Stop,
}

/// Exactly `jargon://dictation/<verb>`, optionally with one trailing slash.
/// Matching is case-sensitive on the string the OS delivers (the `url` crate
/// already lowercases the scheme), so `Dictation` or `TOGGLE` are rejected.
/// Queries, fragments, userinfo, ports, extra segments and percent-encoding
/// never match a verb, so they fall out as None without special cases.
pub fn parse(url: &str) -> Option<Verb> {
    let rest = url.strip_prefix("jargon://dictation/")?;
    match rest.strip_suffix('/').unwrap_or(rest) {
        "toggle" => Some(Verb::Toggle),
        "start" => Some(Verb::Start),
        "stop" => Some(Verb::Stop),
        _ => None,
    }
}

pub const DEBOUNCE: Duration = Duration::from_millis(400);

/// Ignores verbs arriving within DEBOUNCE of the previous accepted one.
/// Time is injected so the rule is testable without sleeping.
#[derive(Default)]
pub struct Debounce {
    accepted: Option<Instant>,
}

impl Debounce {
    pub const fn new() -> Self {
        Self { accepted: None }
    }
    pub fn accept(&mut self, now: Instant) -> bool {
        if self
            .accepted
            .is_some_and(|last| now.saturating_duration_since(last) < DEBOUNCE)
        {
            return false;
        }
        self.accepted = Some(now);
        true
    }
}

/// Parse, then opt-in, then debounce. `enabled` is read only for a URL that
/// parses, and a verb ignored for being disabled does not start a debounce window.
pub fn admit(
    url: &str,
    enabled: impl FnOnce() -> bool,
    debounce: &mut Debounce,
    now: Instant,
) -> Option<Verb> {
    let verb = parse(url)?;
    (enabled() && debounce.accept(now)).then_some(verb)
}

/// True for an argument that is a jargon:// URL (second-launch arguments).
pub fn is_url_argument(argument: &str) -> bool {
    argument
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("jargon:/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_exactly_the_three_verbs() {
        assert_eq!(parse("jargon://dictation/toggle"), Some(Verb::Toggle));
        assert_eq!(parse("jargon://dictation/start"), Some(Verb::Start));
        assert_eq!(parse("jargon://dictation/stop"), Some(Verb::Stop));
        // One trailing slash is how some URL normalizers print an empty last segment.
        assert_eq!(parse("jargon://dictation/toggle/"), Some(Verb::Toggle));
    }

    #[test]
    fn rejects_everything_that_could_carry_a_payload_or_another_target() {
        for url in [
            "",
            "jargon://dictation",
            "jargon://dictation/",
            "jargon://dictation//toggle",
            "jargon://dictation/toggle?text=hello",
            "jargon://dictation/toggle?",
            "jargon://dictation/toggle#frag",
            "jargon://dictation/toggle#",
            "jargon://dictation/toggle/extra",
            "jargon://dictation/toggle//",
            "jargon://dictation/start/stop",
            "jargon://dictation/pause",
            "jargon://dictation/toggle ",
            "jargon://dictation/toggle\n",
            "jargon://dictation/%74oggle",
            "jargon://dictation/toggle;start",
            "jargon://dictation/Toggle",
            "jargon://dictation/STOP",
            "jargon://Dictation/toggle",
            "jargon://settings/toggle",
            "jargon://dictation.evil/toggle",
            "jargon://user@dictation/toggle",
            "jargon://user:pw@dictation/toggle",
            "jargon://dictation:80/toggle",
            "jargon:dictation/toggle",
            "jargon:///dictation/toggle",
            "jargon://dictation/../dictation/toggle",
            "JARGON://dictation/toggle",
            "jargon-x://dictation/toggle",
            "https://dictation/toggle",
            "http://jargon://dictation/toggle",
            "toggle",
            "insert this text",
        ] {
            assert_eq!(parse(url), None, "{url:?} must be ignored");
        }
    }

    #[test]
    fn debounce_drops_a_verb_within_400ms_of_the_last_accepted_one() {
        let t0 = Instant::now();
        let mut debounce = Debounce::default();
        assert!(debounce.accept(t0));
        assert!(!debounce.accept(t0 + Duration::from_millis(1)));
        assert!(!debounce.accept(t0 + Duration::from_millis(399)));
        // The window is measured from the last ACCEPTED verb, not the last dropped one.
        assert!(debounce.accept(t0 + Duration::from_millis(400)));
        assert!(!debounce.accept(t0 + Duration::from_millis(700)));
        assert!(debounce.accept(t0 + Duration::from_millis(800)));
    }

    #[test]
    fn a_disabled_preference_ignores_verbs_and_does_not_start_a_window() {
        let t0 = Instant::now();
        let mut debounce = Debounce::default();
        let url = "jargon://dictation/start";
        assert_eq!(admit(url, || false, &mut debounce, t0), None);
        // The same instant is still accepted once the user opts in.
        assert_eq!(admit(url, || true, &mut debounce, t0), Some(Verb::Start));
        assert_eq!(
            admit(url, || true, &mut debounce, t0 + Duration::from_millis(10)),
            None
        );
    }

    #[test]
    fn unparsable_urls_never_consult_the_preference() {
        let mut debounce = Debounce::default();
        let verb = admit(
            "jargon://dictation/toggle?x=1",
            || panic!("preference read for a rejected URL"),
            &mut debounce,
            Instant::now(),
        );
        assert_eq!(verb, None);
    }

    #[test]
    fn recognizes_second_launch_url_arguments_only() {
        assert!(is_url_argument("jargon://dictation/toggle"));
        assert!(is_url_argument("JARGON://anything"));
        assert!(!is_url_argument("--background"));
        assert!(!is_url_argument("é"));
        assert!(!is_url_argument(""));
    }
}
