//! Server-side sessions and conversation history (AGENTS.md rule 4).
//!
//! The client holds only an opaque token. History is kept here, in memory, so a client
//! can't forge assistant turns or add a system message. Each session:
//! - expires a fixed time after creation;
//! - keeps at most `max_turns` question-and-answer pairs, dropping the oldest;
//! - runs one chat at a time (a second concurrent request is refused).
//!
//! Phase 3 replaces the bare random token with a signed one bound to a Turnstile check.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::time::Instant;

use crate::config::SessionConfig;
use crate::util::{is_lower_hex, random_hex};

const TOKEN_BYTES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub user: String,
    pub assistant: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("unknown or expired session")]
    NotFound,
    #[error("a reply is already streaming for this session")]
    Busy,
    #[error("too many active sessions")]
    Full,
    #[error("no randomness available")]
    Random,
}

#[derive(Debug)]
struct Session {
    expires_at: Instant,
    history: VecDeque<Turn>,
    busy: bool,
}

#[derive(Debug)]
struct Inner {
    sessions: Mutex<HashMap<String, Session>>,
    ttl: Duration,
    max_turns: usize,
    max_sessions: usize,
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    inner: Arc<Inner>,
}

impl SessionStore {
    pub fn new(config: &SessionConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                sessions: Mutex::new(HashMap::new()),
                ttl: config.ttl(),
                max_turns: config.max_turns,
                max_sessions: config.max_sessions,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        // A panic while holding the lock can't leave the map half-updated, so carry on.
        self.inner
            .sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn ttl(&self) -> Duration {
        self.inner.ttl
    }

    /// Start a session and return its token.
    pub fn create(&self) -> Result<String, SessionError> {
        let token = random_hex(TOKEN_BYTES).map_err(|_| SessionError::Random)?;
        let now = Instant::now();
        let mut sessions = self.lock();
        if sessions.len() >= self.inner.max_sessions {
            sessions.retain(|_, s| s.expires_at > now);
            if sessions.len() >= self.inner.max_sessions {
                return Err(SessionError::Full);
            }
        }
        sessions.insert(
            token.clone(),
            Session {
                expires_at: now + self.inner.ttl,
                history: VecDeque::new(),
                busy: false,
            },
        );
        Ok(token)
    }

    /// Claim the session for one chat. The claim ends when the returned `ActiveTurn` is
    /// committed or dropped (for example when the client disconnects mid-stream).
    pub fn begin(&self, token: &str) -> Result<ActiveTurn, SessionError> {
        if !is_lower_hex(token, TOKEN_BYTES * 2) {
            return Err(SessionError::NotFound);
        }
        let now = Instant::now();
        let mut sessions = self.lock();
        let session = sessions.get_mut(token).ok_or(SessionError::NotFound)?;
        if session.expires_at <= now {
            sessions.remove(token);
            return Err(SessionError::NotFound);
        }
        if session.busy {
            return Err(SessionError::Busy);
        }
        session.busy = true;
        Ok(ActiveTurn {
            store: self.clone(),
            token: token.to_owned(),
            history: session.history.iter().cloned().collect(),
        })
    }

    /// Drop expired sessions; returns how many were removed.
    pub fn purge_expired(&self) -> usize {
        let now = Instant::now();
        let mut sessions = self.lock();
        let before = sessions.len();
        sessions.retain(|_, s| s.expires_at > now);
        before - sessions.len()
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }
}

/// One chat in progress. Holds a snapshot of the history taken when it began.
#[derive(Debug)]
pub struct ActiveTurn {
    store: SessionStore,
    token: String,
    history: Vec<Turn>,
}

impl ActiveTurn {
    pub fn history(&self) -> &[Turn] {
        &self.history
    }

    /// Record the finished question and answer, keeping at most `max_turns` pairs.
    pub fn commit(self, user: String, assistant: String) {
        let max_turns = self.store.inner.max_turns;
        {
            let mut sessions = self.store.lock();
            if let Some(session) = sessions.get_mut(&self.token) {
                session.history.push_back(Turn { user, assistant });
                while session.history.len() > max_turns {
                    session.history.pop_front();
                }
            }
        }
        // The lock is released above; dropping `self` now clears the busy flag.
    }
}

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        if let Some(session) = self.store.lock().get_mut(&self.token) {
            session.busy = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(max_turns: usize, max_sessions: usize) -> SessionStore {
        SessionStore::new(&SessionConfig {
            ttl_secs: 1800,
            max_turns,
            max_sessions,
        })
    }

    #[tokio::test]
    async fn tokens_are_random_and_unknown_ones_are_refused() {
        let s = store(6, 10);
        let a = s.create().unwrap();
        let b = s.create().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert_eq!(s.begin("nope").unwrap_err(), SessionError::NotFound);
        assert_eq!(
            s.begin(&"0".repeat(64)).unwrap_err(),
            SessionError::NotFound
        );
        assert_eq!(
            s.begin(&a.to_uppercase()).unwrap_err(),
            SessionError::NotFound
        );
    }

    #[tokio::test]
    async fn history_is_capped_at_max_turns() {
        let s = store(2, 10);
        let token = s.create().unwrap();
        for i in 0..5 {
            let turn = s.begin(&token).unwrap();
            assert!(turn.history().len() <= 2);
            turn.commit(format!("q{i}"), format!("a{i}"));
        }
        let turn = s.begin(&token).unwrap();
        let users: Vec<_> = turn.history().iter().map(|t| t.user.as_str()).collect();
        assert_eq!(users, ["q3", "q4"], "oldest turns are dropped first");
    }

    #[tokio::test]
    async fn one_chat_at_a_time_per_session() {
        let s = store(6, 10);
        let token = s.create().unwrap();
        let first = s.begin(&token).unwrap();
        assert_eq!(s.begin(&token).unwrap_err(), SessionError::Busy);
        drop(first); // e.g. the client disconnected mid-stream
        let again = s.begin(&token).unwrap();
        assert!(
            again.history().is_empty(),
            "an abandoned turn is not recorded"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn sessions_expire() {
        let s = store(6, 10);
        let token = s.create().unwrap();
        s.begin(&token).unwrap();
        tokio::time::advance(Duration::from_secs(1799)).await;
        s.begin(&token).unwrap();
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(s.begin(&token).unwrap_err(), SessionError::NotFound);
        assert!(s.is_empty(), "an expired session is removed when touched");

        s.create().unwrap();
        tokio::time::advance(Duration::from_secs(1800)).await;
        assert_eq!(s.purge_expired(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn session_count_is_capped() {
        let s = store(6, 2);
        s.create().unwrap();
        s.create().unwrap();
        assert_eq!(s.create().unwrap_err(), SessionError::Full);
        tokio::time::advance(Duration::from_secs(1800)).await;
        s.create().unwrap(); // expired sessions make room
        assert_eq!(s.len(), 1);
    }
}
