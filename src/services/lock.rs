use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::pam::{self, Session};
use crate::changes;
use crate::{PamConfig, PamError, PamResult, Service};

// set by Lock::start, taken by the event loop when it wakes
static REQUESTED: AtomicBool = AtomicBool::new(false);

// the pam service file in /etc/pam.d that checks the password
const PAM_SERVICE: &str = "login";

// what the lock screen shows while App::lock holds the session
#[derive(Default)]
pub struct Lock {
    active: bool,
    checking: bool,

    // the last authentication attempt was rejected or failed
    failed: bool,

    authenticated_at: Option<Instant>,
    unlock_transition: Duration,
    attempt: Option<Arc<Session>>,
}

// changes through authentication attempts rather than polling
impl Service for Lock {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {}
}

impl Lock {
    /// Whether the Wayland backend has a pending or active session lock.
    pub fn active(&self) -> bool {
        self.active
    }

    pub(crate) fn set_active(active: bool) {
        Self::write().active = active;
    }

    // an authentication attempt is in progress
    pub fn checking(&self) -> bool {
        self.checking
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Progress of the closing transition after successful authentication.
    pub fn unlock_progress(&self) -> Option<f32> {
        self.unlock_progress_at(Instant::now())
    }

    fn unlock_progress_at(&self, now: Instant) -> Option<f32> {
        let elapsed = now.saturating_duration_since(self.authenticated_at?);
        if elapsed >= self.unlock_transition {
            return Some(1.0);
        }
        Some(elapsed.as_secs_f32() / self.unlock_transition.as_secs_f32())
    }

    pub(crate) fn unlocked(&self) -> bool {
        self.unlock_ready_at(Instant::now())
    }

    fn unlock_ready_at(&self, now: Instant) -> bool {
        self.authenticated_at
            .is_some_and(|started| now.saturating_duration_since(started) >= self.unlock_transition)
    }

    /*
     * locks the session with the view given to App::lock, from a button,
     * an ipc call or a thread; does nothing while already locked
     */
    pub fn start() {
        REQUESTED.store(true, Ordering::Relaxed);

        changes::mark_all();
    }

    pub(crate) fn take_request() -> bool {
        REQUESTED.swap(false, Ordering::Relaxed)
    }

    // a new lock starts clean, not with the last one's unlocked or failed state
    pub(crate) fn reset() {
        let attempt = {
            let mut lock = Self::write();
            let attempt = lock.attempt.take();
            if let Some(attempt) = &attempt {
                attempt.abort();
            }
            *lock = Self::default();
            attempt
        };
        if let Some(attempt) = attempt {
            pam::abort_session(&attempt);
        }
    }

    /*
     * pam can take seconds to answer, so it runs on its own thread
     * and the screen unlocks only if it accepts the password
     */
    pub fn unlock(password: &str) {
        Self::unlock_with_transition(password, Duration::ZERO);
    }

    /// Checks the password immediately and keeps the session locked for
    /// `duration` after PAM accepts it, allowing the view to animate out.
    pub fn unlock_with_transition(password: &str, duration: Duration) {
        let _ = Self::begin(
            PamConfig::new(PAM_SERVICE),
            Some(String::from(password)),
            duration,
        );
    }

    /// Starts interactive unlocking for the current user. Use `Pam` to read and answer prompts.
    pub fn authenticate(config: PamConfig) -> Result<(), PamError> {
        Self::begin(config, None, Duration::ZERO)
    }

    /// Cancels this lock's authentication attempt and keeps the session locked.
    pub fn abort() {
        let attempt = {
            let mut lock = Self::write();
            let attempt = lock.attempt.take();
            if let Some(attempt) = &attempt {
                attempt.abort();
            }
            lock.checking = false;
            lock.failed = false;
            lock.authenticated_at = None;
            attempt
        };
        if let Some(attempt) = attempt {
            pam::abort_session(&attempt);
        }
    }

    fn begin(
        config: PamConfig,
        password: Option<String>,
        unlock_transition: Duration,
    ) -> Result<(), PamError> {
        let config = config.for_lock()?;
        let attempt = Arc::new(Session::default());
        {
            let mut lock = Self::write();
            if lock.checking
                || (lock.authenticated_at.is_some() && !lock.unlock_transition.is_zero())
            {
                lock.quiet();
                return Err(PamError::Busy);
            }
            lock.checking = true;
            lock.failed = false;
            lock.authenticated_at = None;
            lock.unlock_transition = unlock_transition;
            lock.attempt = Some(attempt.clone());
        }
        // Views can read both services in either order, so their write guards must never overlap.
        let result = pam::start(config, password, attempt.clone(), Some(Self::finished));
        if result.is_err() {
            let mut lock = Self::write();
            if attempt.is_current(&lock.attempt) {
                lock.attempt = None;
                lock.checking = false;
                lock.failed = true;
            } else {
                lock.quiet();
            }
        }
        result
    }

    fn finished(attempt: &Arc<Session>, result: &PamResult) {
        let mut lock = Self::write();
        if !attempt.is_current(&lock.attempt) {
            lock.quiet();
            return;
        }
        lock.attempt = None;
        lock.checking = false;
        lock.failed = matches!(result, PamResult::Rejected(_) | PamResult::Error(_));
        let authenticated_at =
            (!attempt.aborted() && *result == PamResult::Success).then(Instant::now);
        lock.authenticated_at = authenticated_at;
        let duration = lock.unlock_transition;
        drop(lock);

        if let Some(started) = authenticated_at
            && !duration.is_zero()
        {
            // Wake even if no output can deliver frame callbacks. The backend
            // still checks authentication and the transition's deadline.
            thread::spawn(move || {
                thread::sleep(duration.saturating_sub(started.elapsed()));
                changes::mark(TypeId::of::<Self>());
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_progress_does_not_release_the_lock_early() {
        let started = Instant::now();
        let duration = Duration::from_millis(320);
        let mut lock = Lock {
            unlock_transition: duration,
            ..Lock::default()
        };

        assert_eq!(lock.unlock_progress_at(started), None);
        assert!(!lock.unlock_ready_at(started + duration));

        lock.authenticated_at = Some(started);
        let halfway = started + duration / 2;
        assert_eq!(lock.unlock_progress_at(halfway), Some(0.5));
        assert!(!lock.unlock_ready_at(halfway));
        assert_eq!(lock.unlock_progress_at(started + duration), Some(1.0));
        assert!(lock.unlock_ready_at(started + duration));

        lock.authenticated_at = None;
        assert!(!lock.unlock_ready_at(started + duration));
    }
}
