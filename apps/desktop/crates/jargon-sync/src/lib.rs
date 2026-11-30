//! Cancellation and lock handling shared by the native service crates.
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use tokio::sync::watch;

/// The lock-poisoning policy of every service crate. A poisoned lock means a thread panicked
/// while changing what the lock guards, so that state is not trusted again: the caller gets
/// `poisoned`, its own "state unavailable" error, and never the guard. Nothing recovers a
/// poisoned lock with `into_inner`.
pub fn lock<T, E>(mutex: &Mutex<T>, poisoned: E) -> Result<MutexGuard<'_, T>, E> {
    mutex.lock().map_err(|_| poisoned)
}

/// Cancels work across threads and tasks; clones share one cancellation. Blocking code polls
/// [`Self::is_cancelled`]; async code awaits [`Self::cancelled`], which wakes as soon as the
/// token is cancelled or its lease runs out.
#[derive(Clone)]
pub struct CancellationToken {
    sender: Arc<watch::Sender<bool>>,
    /// A lease every clone shares: once it passes the token reads as cancelled.
    lease: Arc<Mutex<Option<Instant>>>,
}
impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}
impl CancellationToken {
    pub fn new() -> Self {
        Self {
            sender: Arc::new(watch::channel(false).0),
            lease: Arc::new(Mutex::new(None)),
        }
    }
    pub fn cancel(&self) {
        self.sender.send_replace(true);
    }
    /// Whether both handles are clones of one token.
    pub fn same_token(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.sender, &other.sender)
    }
    /// Shortens the shared lease; it can never be extended. A poisoned lease cancels.
    pub fn restrict_deadline(&self, deadline: Instant) {
        let Ok(mut lease) = self.lease.lock() else {
            self.cancel();
            return;
        };
        *lease = Some(lease.map_or(deadline, |old| old.min(deadline)));
        drop(lease);
        // Wake waiters so they re-arm on the shorter lease.
        self.sender.send_modify(|_| {});
    }
    pub fn is_cancelled(&self) -> bool {
        *self.sender.borrow()
            || self
                .lease
                .lock()
                .map_or(true, |lease| lease.is_some_and(|at| Instant::now() >= at))
    }
    /// Resolves once the token is cancelled or its lease has passed.
    pub async fn cancelled(&self) {
        let mut changes = self.sender.subscribe();
        loop {
            changes.borrow_and_update();
            if self.is_cancelled() {
                return;
            }
            let Ok(lease) = self.lease.lock().map(|lease| *lease) else {
                return;
            };
            match lease {
                Some(at) => tokio::select! {
                    _ = tokio::time::sleep_until(at.into()) => return,
                    changed = changes.changed() => if changed.is_err() { return },
                },
                None => {
                    if changes.changed().await.is_err() {
                        return;
                    }
                }
            }
        }
    }
    /// Resolves once this token or `other` is cancelled.
    pub async fn cancelled_or(&self, other: &Self) {
        tokio::select! {
            _ = self.cancelled() => {}
            _ = other.cancelled() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn a_lease_cancels_existing_waiters_and_cannot_be_extended() {
        let token = CancellationToken::new();
        let waiter = token.clone();
        let task = tokio::spawn(async move { waiter.cancelled().await });
        token.restrict_deadline(Instant::now() + Duration::from_millis(5));
        token.restrict_deadline(Instant::now() + Duration::from_secs(60));
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(token.is_cancelled());
    }

    #[tokio::test]
    async fn cancel_wakes_a_waiter_on_another_task() {
        let token = CancellationToken::new();
        let waiter = token.clone();
        let task = tokio::spawn(async move { waiter.cancelled().await });
        tokio::task::yield_now().await;
        token.cancel();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn a_poisoned_lock_is_refused_with_the_callers_error() {
        let mutex = Arc::new(Mutex::new(0));
        let poisoner = mutex.clone();
        std::thread::spawn(move || {
            let _guard = poisoner.lock().unwrap();
            panic!("poison");
        })
        .join()
        .unwrap_err();
        assert_eq!(lock(&mutex, "unavailable").err(), Some("unavailable"));
    }
}
