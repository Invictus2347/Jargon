//! Single-use native output approval. This object is never serialized.
use crate::dictation::DictationKey;
use std::time::{Duration, Instant};
struct Binding {
    token: String,
    key: DictationKey,
    text: [u8; 32],
    target: [u8; 32],
    policy: u64,
    issued: Instant,
}
#[derive(Default)]
pub struct CommitGate {
    pending: Option<Binding>,
    attempted: bool,
}
impl CommitGate {
    pub fn attempted(&self) -> bool {
        self.attempted
    }
    pub fn invalidate_pending(&mut self) {
        self.pending = None;
    }
    pub fn clear(&mut self) {
        self.pending = None;
        self.attempted = false;
    }
    pub fn issue(
        &mut self,
        key: DictationKey,
        text: [u8; 32],
        target: [u8; 32],
        policy: u64,
        now: Instant,
    ) -> Result<String, String> {
        if self.attempted {
            return Err(
                "Insertion was already attempted. Check the destination before copying.".into(),
            );
        }
        let token = uuid::Uuid::new_v4().to_string();
        self.pending = Some(Binding {
            token: token.clone(),
            key,
            text,
            target,
            policy,
            issued: now,
        });
        Ok(token)
    }
    pub fn authorize(
        &mut self,
        token: &str,
        key: &DictationKey,
        text: [u8; 32],
        target: [u8; 32],
        policy: u64,
        now: Instant,
    ) -> bool {
        if self.attempted
            || !self.pending.as_ref().is_some_and(|p| {
                p.token == token
                    && p.key == *key
                    && p.text == text
                    && p.target == target
                    && p.policy == policy
                    && now.saturating_duration_since(p.issued) <= Duration::from_secs(30)
            })
        {
            return false;
        }
        self.pending = None;
        self.attempted = true;
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn key() -> DictationKey {
        DictationKey {
            session_id: "session".into(),
            generation: 2,
            revision_id: 3,
        }
    }
    #[test]
    fn commit_is_bound_to_every_native_authority_dimension_and_used_once() {
        let mut gate = CommitGate::default();
        let now = Instant::now();
        let key = key();
        let token = gate.issue(key.clone(), [1; 32], [2; 32], 4, now).unwrap();
        let mut edited = key.clone();
        edited.revision_id += 1;
        assert!(!gate.authorize(&token, &edited, [1; 32], [2; 32], 4, now));
        assert!(!gate.authorize(&token, &key, [9; 32], [2; 32], 4, now));
        assert!(!gate.authorize(&token, &key, [1; 32], [9; 32], 4, now));
        assert!(!gate.authorize(&token, &key, [1; 32], [2; 32], 5, now));
        assert!(gate.authorize(&token, &key, [1; 32], [2; 32], 4, now));
        assert!(!gate.authorize(&token, &key, [1; 32], [2; 32], 4, now));
        assert!(gate.issue(key, [1; 32], [2; 32], 4, now).is_err());
    }
    #[test]
    fn cancellation_edit_or_expiration_rejects_late_dispatch() {
        let mut gate = CommitGate::default();
        let now = Instant::now();
        let key = key();
        let token = gate.issue(key.clone(), [1; 32], [2; 32], 4, now).unwrap();
        gate.invalidate_pending();
        assert!(!gate.authorize(&token, &key, [1; 32], [2; 32], 4, now));
        let token = gate.issue(key.clone(), [1; 32], [2; 32], 4, now).unwrap();
        assert!(!gate.authorize(
            &token,
            &key,
            [1; 32],
            [2; 32],
            4,
            now + Duration::from_secs(31)
        ));
        gate.clear();
        assert!(!gate.authorize(&token, &key, [1; 32], [2; 32], 4, now));
    }
}
