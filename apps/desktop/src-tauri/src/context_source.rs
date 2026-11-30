//! Memory-only native context state shared by selected text and focused window text. Root
//! owns revision creation and transport; each kind keeps its own state, grant and contracts.
use crate::dictation::DictationKey;
use jargon_insertion::context_source::{
    Broker, Captured, Consent, ContextKind, ContextMode, Evidence, Failure, Frozen, RouteBinding,
    SourcePolicy,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// Where the two kinds differ above the native broker.
pub trait ContextSource: ContextKind {
    /// The kind's exported view, built from the shared state.
    type View;
    /// Evidence method the compose request carries for this kind.
    const METHOD: &'static str;
    const SCOPE: jargon_compose::ContextScope;
    /// Shown when the draft changed while this kind's context was still unresolved.
    const DRAFT_CHANGED: &'static str;
    fn message(error: Self::Error) -> &'static str;
    fn view(
        sequence: u32,
        session: DictationKey,
        phase: Phase,
        preview: Option<Self::Preview>,
        error: Option<Self::Error>,
        error_message: Option<String>,
    ) -> Self::View;
    /// When true, a refresh must read the same source again ([`Captured::source_id`]).
    fn refreshes_same_source() -> bool;
    /// Reply facts for the exact text the evidence carries.
    fn reply_facts(facts: &Self::Facts) -> ReplyFacts;
}

/// The mail thread the text was read from and the focused field that will receive the
/// result, for the same capture, when the source exposed them.
pub type ReplyFacts = (
    Option<jargon_compose::ReplyGrounding>,
    Option<jargon_compose::DestinationContext>,
);

/// Shared lifecycle; each kind exports it as its own phase contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Off,
    Capturing,
    Ready,
    Expired,
    Unavailable,
}

fn fail<K: ContextKind>(failure: Failure) -> K::Error {
    failure.into()
}

pub struct CaptureWork<K: ContextSource> {
    id: String,
    session: DictationKey,
    broker: Broker<K>,
    cancel: Arc<AtomicBool>,
    mode: ContextMode,
    policy: SourcePolicy<K>,
    consent: Consent<K>,
    /// The source a refresh must read again ([`ContextSource::refreshes_same_source`]).
    expected_source: Option<String>,
}
pub struct CaptureResult<K: ContextSource> {
    id: String,
    session: DictationKey,
    result: Result<Captured<K>, K::Error>,
}
impl<K: ContextSource> CaptureWork<K> {
    /// Run outside authority locks, before Jargon's panel can change source focus.
    pub fn run(self) -> CaptureResult<K> {
        self.run_before(std::time::Instant::now() + std::time::Duration::from_millis(750))
    }
    pub fn run_before(self, deadline: std::time::Instant) -> CaptureResult<K> {
        self.run_before_while(deadline, &|| true)
    }
    pub fn run_before_while(
        self,
        deadline: std::time::Instant,
        allowed: &dyn Fn() -> bool,
    ) -> CaptureResult<K> {
        CaptureResult {
            id: self.id,
            session: self.session,
            result: self
                .broker
                .capture_before_while(
                    self.mode,
                    &self.policy,
                    Some(&self.consent),
                    &self.cancel,
                    deadline,
                    allowed,
                )
                .and_then(|captured| {
                    if self.expected_source.as_ref().is_some_and(|expected| {
                        captured
                            .source_id(&self.policy, &self.consent)
                            .ok()
                            .flatten()
                            .as_ref()
                            != Some(expected)
                    }) {
                        return Err(fail::<K>(Failure::SourceChanged));
                    }
                    Ok(captured)
                }),
        }
    }
}
pub struct FrozenContext<K: ContextSource> {
    session: DictationKey,
    frozen: Frozen<K>,
}
pub struct DispatchEvidence<K: ContextSource> {
    session: DictationKey,
    evidence: Evidence<K>,
    route: RouteBinding,
}
impl<K: ContextSource> FrozenContext<K> {
    /// Root must call after queue/loading waits, immediately before compiling/dispatching.
    pub fn for_dispatch(
        self,
        current: &DictationKey,
        mode: ContextMode,
        policy: &SourcePolicy<K>,
        consent: Option<&Consent<K>>,
    ) -> Result<DispatchEvidence<K>, K::Error> {
        if &self.session != current {
            return Err(fail::<K>(Failure::Cancelled));
        }
        if mode != ContextMode::Jargonize {
            return Err(fail::<K>(Failure::Disabled));
        }
        let route = consent.ok_or(Failure::ConsentRequired)?;
        let evidence = self.frozen.for_dispatch(policy, route)?;
        Ok(DispatchEvidence {
            session: self.session,
            evidence,
            route: route.binding().clone(),
        })
    }
}
impl<K: ContextSource> DispatchEvidence<K> {
    /// Native bridge to grounded reply review; preserves the original lease age and identity.
    pub fn into_reply_snapshot(
        mut self,
        label: String,
    ) -> Result<crate::reply::NativeReplySnapshot, K::Error> {
        self.evidence.refresh_age()?;
        let (grounding, destination) = self.reply_facts();
        Ok(crate::reply::NativeReplySnapshot {
            context_id: self.evidence.id.clone(),
            source_fingerprint: self.evidence.source_identity.clone(),
            label,
            text: self.evidence.text.to_string(),
            method: K::METHOD.into(),
            age_ms: self.evidence.age_ms,
            grounding,
            destination,
        })
    }
    /// Reply facts for the exact text this evidence carries.
    pub fn reply_facts(&self) -> ReplyFacts {
        K::reply_facts(&self.evidence.facts)
    }
    pub fn deadline(&self) -> Result<std::time::Instant, K::Error> {
        self.evidence.deadline()
    }
    /// No dispatch here. Apply only to the matching native compiler request.
    /// Existing byte/token budgets and provenance validation remain mandatory.
    pub fn apply(self, request: &mut jargon_compose::ComposeRequestV1) -> Result<(), K::Error> {
        let identity = &request.identity;
        if identity.session_id != self.session.session_id
            || identity.generation != self.session.generation
            || identity.revision_id != self.session.revision_id
        {
            return Err(fail::<K>(Failure::Cancelled));
        }
        if request.controls.mode != jargon_compose::Mode::Jargonize || request.controls.literal {
            return Err(fail::<K>(Failure::Disabled));
        }
        validate_route::<K>(&self.route, request)?;
        let mut value = self.evidence;
        value.refresh_age()?;
        request.controls.context_scope = K::SCOPE;
        request.evidence.retain(|item| item.method != K::METHOD);
        request.evidence.push(jargon_compose::Evidence {
            id: value.id,
            method: K::METHOD.into(),
            source_identity: value.source_identity,
            consent_revision: value.consent_revision,
            age_ms: value.age_ms,
            bounds: value.bounds,
            truncated: value.truncated,
            text: value.text.to_string(),
        });
        Ok(())
    }
}

/// Shared dispatch boundary: provider consent and settings revisions are independent.
pub fn validate_route<K: ContextSource>(
    route: &RouteBinding,
    request: &jargon_compose::ComposeRequestV1,
) -> Result<(), K::Error> {
    if request.policy.consent_revision != route.consent_revision
        || request.connection.connection_profile_id != route.profile_id
        || request.connection.model_profile_revision != route.model_revision
        || request.connection.approved_origin != route.approved_origin
    {
        return Err(fail::<K>(Failure::RouteChanged));
    }
    Ok(())
}

pub struct ContextState<K: ContextSource> {
    broker: Broker<K>,
    sequence: u32,
    session: Option<DictationKey>,
    pending: Option<(String, Arc<AtomicBool>)>,
    captured: Option<Captured<K>>,
    /// The source the last capture read; set only when [`ContextSource::refreshes_same_source`].
    source_id: Option<String>,
    phase: Phase,
    error: Option<K::Error>,
}
impl<K: ContextSource> Default for ContextState<K> {
    fn default() -> Self {
        Self {
            broker: Broker::default(),
            sequence: 0,
            session: None,
            pending: None,
            captured: None,
            source_id: None,
            phase: Phase::Off,
            error: None,
        }
    }
}
fn require_new_revision<K: ContextSource>(
    previous: &DictationKey,
    next: &DictationKey,
) -> Result<(), K::Error> {
    if previous.session_id != next.session_id
        || previous.generation != next.generation
        || next.revision_id <= previous.revision_id
    {
        return Err(fail::<K>(Failure::InvalidInput));
    }
    Ok(())
}
impl<K: ContextSource> ContextState<K> {
    /// An edited revision must resolve prior context explicitly, never silently omit it.
    pub fn requested_for(&self, current: &DictationKey) -> bool {
        self.phase != Phase::Off
            && self.session.as_ref().is_some_and(|known| {
                known.session_id == current.session_id && known.generation == current.generation
            })
    }
    /// Rebase only a retained current lease; its native source, deadline and grants are unchanged.
    pub fn rebase_for_reply(
        &mut self,
        previous: &DictationKey,
        next: &DictationKey,
    ) -> Result<(), K::Error> {
        require_new_revision::<K>(previous, next)?;
        if self.phase == Phase::Off {
            return Ok(());
        }
        if self.session.as_ref() != Some(previous) || self.pending.is_some() {
            return Err(fail::<K>(Failure::Cancelled));
        }
        self.session = Some(next.clone());
        self.sequence = self.sequence.saturating_add(1);
        Ok(())
    }
    pub fn invalidate_for_edit(&mut self, current: &DictationKey) {
        let requested = self.requested_for(current);
        let source_id = self.source_id.clone();
        self.clear();
        if requested {
            self.source_id = source_id;
            self.session = Some(current.clone());
            self.phase = Phase::Unavailable;
            self.error = Some(fail::<K>(Failure::Cancelled));
        }
    }
    fn require_advance(
        &self,
        previous: &DictationKey,
        next: &DictationKey,
    ) -> Result<(), K::Error> {
        require_new_revision::<K>(previous, next)?;
        if self.session.as_ref().is_some_and(|known| {
            known.session_id == next.session_id
                && known.generation == next.generation
                && next.revision_id <= known.revision_id
        }) {
            return Err(fail::<K>(Failure::InvalidInput));
        }
        Ok(())
    }
    /// Pure state clear plus atomic capture cancellation; contains no clipboard/output authority.
    pub fn clear(&mut self) {
        self.sequence = self.sequence.saturating_add(1);
        if let Some((_, cancel)) = self.pending.take() {
            cancel.store(true, Ordering::Release);
        }
        self.broker.purge();
        self.captured = None;
        self.source_id = None;
        self.session = None;
        self.phase = Phase::Off;
        self.error = None;
    }
    /// True when the current capture can be shown and sent.
    pub fn is_ready(&self) -> bool {
        self.phase == Phase::Ready
    }
    /// True when a refresh has a source to read again.
    pub fn can_refresh(&self) -> bool {
        self.source_id.is_some()
    }
    /// Forget the source so the next capture may read a different one.
    pub fn choose_new_source(&mut self) {
        self.clear();
    }
    /// Capture and Refresh both require a NEW native revision. Renderer supplies only previous key.
    pub fn begin_capture(
        &mut self,
        previous: &DictationKey,
        next: &DictationKey,
        mode: ContextMode,
        policy: SourcePolicy<K>,
        consent: Option<Consent<K>>,
    ) -> Result<CaptureWork<K>, K::Error> {
        self.require_advance(previous, next)?;
        self.capture_new(next, mode, policy, consent)
    }
    /// Native pre-recording entry only: initialize an empty state at a newly allocated key.
    pub fn begin_session_capture(
        &mut self,
        next: &DictationKey,
        mode: ContextMode,
        policy: SourcePolicy<K>,
        consent: Option<Consent<K>>,
    ) -> Result<CaptureWork<K>, K::Error> {
        if self.session.is_some() || self.pending.is_some() || next.revision_id != 1 {
            return Err(fail::<K>(Failure::Cancelled));
        }
        self.capture_new(next, mode, policy, consent)
    }
    fn capture_new(
        &mut self,
        next: &DictationKey,
        mode: ContextMode,
        policy: SourcePolicy<K>,
        consent: Option<Consent<K>>,
    ) -> Result<CaptureWork<K>, K::Error> {
        if mode != ContextMode::Jargonize {
            return Err(fail::<K>(Failure::Disabled));
        }
        let consent = consent.ok_or(Failure::ConsentRequired)?;
        let expected_source = self.source_id.clone();
        self.clear();
        self.source_id = expected_source.clone();
        self.session = Some(next.clone());
        self.phase = Phase::Capturing;
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending = Some((id.clone(), cancel.clone()));
        Ok(CaptureWork {
            id,
            session: next.clone(),
            broker: self.broker.clone(),
            cancel,
            mode,
            policy,
            consent,
            expected_source,
        })
    }
    pub fn finish_capture(
        &mut self,
        result: CaptureResult<K>,
        current: &DictationKey,
        policy: &SourcePolicy<K>,
        consent: Option<&Consent<K>>,
    ) -> Result<K::View, K::Error> {
        if self.session.as_ref() != Some(current)
            || &result.session != current
            || self
                .pending
                .as_ref()
                .is_none_or(|(id, cancel)| id != &result.id || cancel.load(Ordering::Acquire))
        {
            return Err(fail::<K>(Failure::Cancelled));
        }
        self.pending = None;
        self.sequence = self.sequence.saturating_add(1);
        match result.result {
            Ok(captured) if K::refreshes_same_source() => {
                // Consent revoked or the source refused while the read ran: settle in
                // Unavailable, so the pane never stays on "Capturing" with no work pending.
                let source = match consent
                    .ok_or(fail::<K>(Failure::ConsentRequired))
                    .and_then(|route| captured.source_id(policy, route))
                {
                    Ok(source) => source,
                    Err(error) => {
                        self.broker.purge();
                        self.phase = Phase::Unavailable;
                        self.error = Some(error);
                        return Ok(self.view(current, policy, consent));
                    }
                };
                if self.source_id.is_some() && self.source_id != source {
                    self.phase = Phase::Unavailable;
                    self.error = Some(fail::<K>(Failure::SourceChanged));
                    return Ok(self.view(current, policy, consent));
                }
                self.source_id = source;
                self.captured = Some(captured);
                self.phase = Phase::Ready;
            }
            Ok(captured) => {
                self.captured = Some(captured);
                self.phase = Phase::Ready;
            }
            Err(error) => {
                self.phase = Phase::Unavailable;
                self.error = Some(error);
            }
        }
        Ok(self.view(current, policy, consent))
    }
    pub fn omit(&mut self, previous: &DictationKey, next: &DictationKey) -> Result<(), K::Error> {
        self.require_advance(previous, next)?;
        self.clear();
        self.session = Some(next.clone());
        Ok(())
    }
    pub fn view(
        &mut self,
        current: &DictationKey,
        policy: &SourcePolicy<K>,
        consent: Option<&Consent<K>>,
    ) -> K::View {
        if self.session.as_ref() != Some(current) {
            let unresolved = self.requested_for(current);
            return K::view(
                self.sequence,
                current.clone(),
                if unresolved {
                    Phase::Unavailable
                } else {
                    Phase::Off
                },
                None,
                unresolved.then(|| fail::<K>(Failure::Cancelled)),
                unresolved.then(|| K::DRAFT_CHANGED.into()),
            );
        }
        let mut preview = None;
        if let Some(captured) = &self.captured {
            let result = consent
                .ok_or(fail::<K>(Failure::ConsentRequired))
                .and_then(|route| captured.preview(policy, route));
            match result {
                Ok(value) => preview = Some(value),
                Err(error) => {
                    self.sequence = self.sequence.saturating_add(1);
                    self.broker.purge();
                    self.captured = None;
                    self.error = Some(error);
                    self.phase = if error == fail::<K>(Failure::Expired) {
                        Phase::Expired
                    } else {
                        Phase::Unavailable
                    };
                }
            }
        }
        K::view(
            self.sequence,
            current.clone(),
            self.phase,
            preview,
            self.error,
            self.error.map(|e| K::message(e).into()),
        )
    }
    pub fn freeze(
        &self,
        current: &DictationKey,
        mode: ContextMode,
        policy: &SourcePolicy<K>,
        consent: Option<&Consent<K>>,
    ) -> Result<FrozenContext<K>, K::Error> {
        if mode != ContextMode::Jargonize {
            return Err(fail::<K>(Failure::Disabled));
        }
        if self.session.as_ref() != Some(current) || self.phase != Phase::Ready {
            return Err(fail::<K>(Failure::Cancelled));
        }
        let route = consent.ok_or(Failure::ConsentRequired)?;
        let frozen = self
            .captured
            .as_ref()
            .ok_or(Failure::Unavailable)?
            .freeze(policy, route)?;
        Ok(FrozenContext {
            session: current.clone(),
            frozen,
        })
    }
}
impl<K: ContextSource> Drop for ContextState<K> {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jargon_insertion::context_source::{ContextRoute, SourceAdmission};
    use jargon_insertion::selection_context::{RouteConsent, SelectionKind, SourceAdapter};
    use jargon_insertion::window_context::{WindowConsent, WindowKind, WindowSourceAdapter};

    /// Fixture values for one kind, so every state rule is checked for both.
    trait Fixture: ContextSource<View: Viewed> {
        fn adapter() -> Self::Adapter;
        fn grant(binding: RouteBinding) -> Consent<Self>;
    }
    /// The parts of a kind's view the tests read.
    trait Viewed {
        fn parts(&self) -> (u32, Phase, bool);
    }
    impl Viewed for crate::selection_context::SelectionContextView {
        fn parts(&self) -> (u32, Phase, bool) {
            (self.sequence, exported(self.phase), self.preview.is_some())
        }
    }
    impl Viewed for crate::window_context::WindowContextView {
        fn parts(&self) -> (u32, Phase, bool) {
            (self.sequence, exported(self.phase), self.preview.is_some())
        }
    }
    /// The shared phase a kind's exported phase was made from.
    fn exported<P: From<Phase> + PartialEq>(phase: P) -> Phase {
        [
            Phase::Off,
            Phase::Capturing,
            Phase::Ready,
            Phase::Expired,
            Phase::Unavailable,
        ]
        .into_iter()
        .find(|shared| P::from(*shared) == phase)
        .expect("every exported phase comes from a shared one")
    }
    impl Fixture for SelectionKind {
        fn adapter() -> SourceAdapter {
            SourceAdapter::TextEditPlainText
        }
        fn grant(binding: RouteBinding) -> RouteConsent {
            RouteConsent::selected_text_grant(binding).unwrap()
        }
    }
    impl Fixture for WindowKind {
        fn adapter() -> WindowSourceAdapter {
            WindowSourceAdapter::TextEditFocusedVisibleText
        }
        fn grant(binding: RouteBinding) -> WindowConsent {
            WindowConsent::window_text_grant(binding).unwrap()
        }
    }
    fn key(revision_id: u32) -> DictationKey {
        DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id,
        }
    }
    fn policy<K: Fixture>() -> SourcePolicy<K> {
        SourcePolicy::reviewed(
            1,
            vec![SourceAdmission::reviewed(
                K::adapter(),
                "fixture".into(),
                "fixture-os".into(),
                "unit-only".into(),
            )
            .unwrap()],
            vec![],
        )
        .unwrap()
    }
    fn consent<K: Fixture>() -> Consent<K> {
        K::grant(RouteBinding {
            route: ContextRoute::Loopback,
            profile_id: "fixture".into(),
            model_revision: 1,
            approved_origin: "http://127.0.0.1:8080".into(),
            consent_revision: 1,
        })
    }
    fn view<K: Fixture>(state: &mut ContextState<K>, revision: u32) -> (u32, Phase, bool) {
        state
            .view(&key(revision), &policy(), Some(&consent()))
            .parts()
    }
    fn failed<K: Fixture>(
        work: &CaptureWork<K>,
        revision: u32,
        error: Failure,
    ) -> CaptureResult<K> {
        CaptureResult {
            id: work.id.clone(),
            session: key(revision),
            result: Err(error.into()),
        }
    }

    #[test]
    fn pre_recording_capture_requires_fresh_empty_state_and_revokes_late_work() {
        fn run<K: Fixture>() {
            let mut state = ContextState::<K>::default();
            let jargonize = ContextMode::Jargonize;
            assert!(state
                .begin_session_capture(&key(2), jargonize, policy(), Some(consent()))
                .is_err());
            assert!(state
                .begin_session_capture(&key(1), ContextMode::Dictate, policy(), Some(consent()))
                .is_err());
            assert!(state
                .begin_session_capture(&key(1), jargonize, policy(), None)
                .is_err());
            let work = state
                .begin_session_capture(&key(1), jargonize, policy(), Some(consent()))
                .unwrap();
            assert!(state
                .begin_session_capture(&key(1), jargonize, policy(), Some(consent()))
                .is_err());
            state.clear();
            let result = work.run_before(std::time::Instant::now());
            assert!(state
                .finish_capture(result, &key(1), &policy(), Some(&consent()))
                .is_err());
            assert_eq!(view(&mut state, 1).1, Phase::Off);
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
    #[test]
    fn state_starts_off_and_omit_refresh_require_advanced_native_revision() {
        fn run<K: Fixture>() {
            let mut state = ContextState::<K>::default();
            assert_eq!(state.view(&key(1), &policy(), None).parts().1, Phase::Off);
            for (next, mode) in [
                (1, ContextMode::Jargonize),
                (2, ContextMode::Dictate),
                (2, ContextMode::Literal),
            ] {
                assert!(state
                    .begin_capture(&key(1), &key(next), mode, policy(), Some(consent()))
                    .is_err());
            }
            assert!(state
                .begin_capture(&key(1), &key(2), ContextMode::Jargonize, policy(), None)
                .is_err());
            let work = state
                .begin_capture(
                    &key(1),
                    &key(2),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            assert_eq!(view(&mut state, 2).1, Phase::Capturing);
            assert!(state.omit(&key(1), &key(2)).is_err());
            state.omit(&key(2), &key(3)).unwrap();
            assert!(work.cancel.load(Ordering::Acquire));
            assert_eq!(view(&mut state, 3).1, Phase::Off);
            assert!(state
                .freeze(&key(3), ContextMode::Jargonize, &policy(), Some(&consent()))
                .is_err());
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
    #[test]
    fn source_failure_is_honest_and_stale_completion_cannot_repopulate() {
        fn run<K: Fixture>() {
            let mut state = ContextState::<K>::default();
            let work = state
                .begin_capture(
                    &key(1),
                    &key(2),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            let shown = state
                .finish_capture(
                    failed(&work, 2, Failure::SourceChanged),
                    &key(2),
                    &policy(),
                    Some(&consent()),
                )
                .unwrap();
            assert_eq!(shown.parts().1, Phase::Unavailable);
            assert!(!shown.parts().2);
            assert_eq!(state.error, Some(Failure::SourceChanged.into()));
            let newer = state
                .begin_capture(
                    &key(2),
                    &key(3),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            assert!(state
                .finish_capture(
                    failed(&work, 2, Failure::SourceChanged),
                    &key(3),
                    &policy(),
                    Some(&consent())
                )
                .is_err());
            state.clear();
            assert!(newer.cancel.load(Ordering::Acquire));
            assert!(state
                .finish_capture(
                    failed(&newer, 3, Failure::SourceChanged),
                    &key(3),
                    &policy(),
                    Some(&consent())
                )
                .is_err());
            assert_eq!(view(&mut state, 3).1, Phase::Off);
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
    #[test]
    fn lifecycle_sequence_advances_before_stale_views_can_restore_context() {
        fn run<K: Fixture>() {
            let mut state = ContextState::<K>::default();
            let off = view(&mut state, 1).0;
            let work = state
                .begin_capture(
                    &key(1),
                    &key(2),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            let capturing = view(&mut state, 2).0;
            assert!(capturing > off);
            let settled = state
                .finish_capture(
                    failed(&work, 2, Failure::Deadline),
                    &key(2),
                    &policy(),
                    Some(&consent()),
                )
                .unwrap()
                .parts()
                .0;
            assert!(settled > capturing);
            state.omit(&key(2), &key(3)).unwrap();
            assert!(view(&mut state, 3).0 > settled);
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
    #[test]
    fn edited_revision_requires_explicit_refresh_or_omit_instead_of_silent_context_free_send() {
        fn run<K: Fixture>() {
            let mut state = ContextState::<K>::default();
            let work = state
                .begin_capture(
                    &key(1),
                    &key(2),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            assert!(state.requested_for(&key(3)));
            assert_eq!(view(&mut state, 3).1, Phase::Unavailable);
            state.invalidate_for_edit(&key(3));
            assert!(work.cancel.load(Ordering::Acquire));
            assert!(state.requested_for(&key(3)));
            assert!(state
                .freeze(&key(3), ContextMode::Jargonize, &policy(), Some(&consent()))
                .is_err());
            state.omit(&key(3), &key(4)).unwrap();
            assert!(!state.requested_for(&key(4)));
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
    #[test]
    fn refresh_identity_survives_unavailable_and_edit_but_explicit_clear_releases_it() {
        fn run<K: Fixture>() {
            let mut state = ContextState::<K>::default();
            state.source_id = Some("a".repeat(64));
            state.session = Some(key(1));
            let work = state
                .begin_capture(
                    &key(1),
                    &key(2),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            assert_eq!(work.expected_source, Some("a".repeat(64)));
            state
                .finish_capture(
                    failed(&work, 2, Failure::SourceChanged),
                    &key(2),
                    &policy(),
                    Some(&consent()),
                )
                .unwrap();
            assert!(state.can_refresh());
            state.invalidate_for_edit(&key(3));
            assert!(state.can_refresh());
            let work = state
                .begin_capture(
                    &key(3),
                    &key(4),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            assert_eq!(work.expected_source, Some("a".repeat(64)));
            state.choose_new_source();
            assert!(!state.can_refresh());
            let work = state
                .begin_capture(
                    &key(4),
                    &key(5),
                    ContextMode::Jargonize,
                    policy(),
                    Some(consent()),
                )
                .unwrap();
            assert!(work.expected_source.is_none());
        }
        run::<WindowKind>();
    }
}
