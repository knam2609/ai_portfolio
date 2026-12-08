//! Server-side sessions and conversation history (AGENTS.md rule 4).
//!
//! The client holds only a token. History is kept here, in memory, so a client can't
//! forge assistant turns or add a system message. Each session:
//! - is created only after a Turnstile check (routes/session.rs);
//! - expires a fixed time after creation;
//! - keeps at most `max_turns` question-and-answer pairs, dropping the oldest;
//! - takes at most `max_messages` questions in all;
//! - runs one chat at a time (a second concurrent request is refused).
//!
//! The token is `id ‖ expiry ‖ HMAC-SHA256(key, id ‖ expiry ‖ client)`, hex encoded.
//! The key is random per process (sessions live in memory, so a restart ends them
//! anyway), and `client` is the visitor's IPv4 address or IPv6 /64. A token is refused
//! if its MAC is wrong, it has expired, or it comes from another client, before the
//! session table is even looked at. The MAC is checked in constant time.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use hmac::Mac;
use tokio::time::Instant;

use crate::client::ClientKey;
use crate::config::SessionConfig;
use crate::util::{from_hex, hmac, is_lower_hex, to_hex};

const ID_BYTES: usize = 16;
const MAC_BYTES: usize = 32;
/// Hex length of a token: id, 8-byte expiry, MAC.
pub const TOKEN_LEN: usize = (ID_BYTES + 8 + MAC_BYTES) * 2;
const DOMAIN: &[u8] = b"portfolio-session-v1";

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
    #[error("this session has asked all the questions it may")]
    Exhausted,
    #[error("no randomness available")]
    Random,
}

#[derive(Debug)]
struct Session {
    expires_at: Instant,
    history: VecDeque<Turn>,
    messages: u32,
    busy: bool,
}

#[derive(Debug)]
struct Inner {
    sessions: Mutex<HashMap<String, Session>>,
    key: [u8; 32],
    /// Token expiry times are seconds after this instant.
    epoch: Instant,
    ttl: Duration,
    max_turns: usize,
    max_sessions: usize,
    max_messages: u32,
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    inner: Arc<Inner>,
}

impl SessionStore {
    pub fn new(config: &SessionConfig) -> Result<Self, SessionError> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|_| SessionError::Random)?;
        Ok(Self {
            inner: Arc::new(Inner {
                sessions: Mutex::new(HashMap::new()),
                key,
                epoch: Instant::now(),
                ttl: config.ttl(),
                max_turns: config.max_turns,
                max_sessions: config.max_sessions,
                max_messages: config.max_messages,
            }),
        })
    }

    fn mac(&self, id: &[u8], expiry: u64, client: ClientKey) -> hmac::Hmac<sha2::Sha256> {
        let mut mac = hmac(&self.inner.key);
        mac.update(DOMAIN);
        mac.update(id);
        mac.update(&expiry.to_be_bytes());
        mac.update(&client.to_bytes());
        mac
    }

    fn seconds_since_epoch(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.inner.epoch).as_secs()
    }

    /// The session id in `token`, if the token is genuine, unexpired and `client`'s.
    fn verify(&self, token: &str, client: ClientKey, now: Instant) -> Option<String> {
        if !is_lower_hex(token, TOKEN_LEN) {
            return None;
        }
        let bytes = from_hex(token)?;
        let (id, rest) = bytes.split_at(ID_BYTES);
        let (expiry, tag) = rest.split_at(8);
        let expiry = u64::from_be_bytes(expiry.try_into().ok()?);
        self.mac(id, expiry, client).verify_slice(tag).ok()?;
        if expiry <= self.seconds_since_epoch(now) {
            return None;
        }
        Some(to_hex(id))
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

    pub fn max_messages(&self) -> u32 {
        self.inner.max_messages
    }

    /// Start a session for `client` and return its token.
    pub fn create(&self, client: ClientKey) -> Result<String, SessionError> {
        let mut id = [0u8; ID_BYTES];
        getrandom::fill(&mut id).map_err(|_| SessionError::Random)?;
        let now = Instant::now();
        let expires_at = now + self.inner.ttl;
        let expiry = self.seconds_since_epoch(expires_at);
        let tag = self.mac(&id, expiry, client).finalize().into_bytes();

        let mut sessions = self.lock();
        if sessions.len() >= self.inner.max_sessions {
            sessions.retain(|_, s| s.expires_at > now);
            if sessions.len() >= self.inner.max_sessions {
                return Err(SessionError::Full);
            }
        }
        sessions.insert(
            to_hex(&id),
            Session {
                expires_at,
                history: VecDeque::new(),
                messages: 0,
                busy: false,
            },
        );
        let mut token = to_hex(&id);
        token.push_str(&to_hex(&expiry.to_be_bytes()));
        token.push_str(&to_hex(&tag));
        Ok(token)
    }

    /// Claim the session for one chat by `client`. The claim ends when the returned
    /// `ActiveTurn` is committed or dropped (for example when the client disconnects
    /// mid-stream). Every claim counts towards `max_messages`.
    pub fn begin(&self, token: &str, client: ClientKey) -> Result<ActiveTurn, SessionError> {
        let now = Instant::now();
        let id = self
            .verify(token, client, now)
            .ok_or(SessionError::NotFound)?;
        let mut sessions = self.lock();
        let session = sessions.get_mut(&id).ok_or(SessionError::NotFound)?;
        if session.expires_at <= now {
            sessions.remove(&id);
            return Err(SessionError::NotFound);
        }
        if session.busy {
            return Err(SessionError::Busy);
        }
        if session.messages >= self.inner.max_messages {
            return Err(SessionError::Exhausted);
        }
        session.messages += 1;
        session.busy = true;
        Ok(ActiveTurn {
            store: self.clone(),
            history: session.history.iter().cloned().collect(),
            id,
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
    id: String,
    history: Vec<Turn>,
}

impl ActiveTurn {
    pub fn history(&self) -> &[Turn] {
        &self.history
    }

    /// The session id (not the token). Only its keyed hash is ever logged.
    pub fn session_id(&self) -> &str {
        &self.id
    }

    /// Record the finished question and answer, keeping at most `max_turns` pairs.
    pub fn commit(self, user: String, assistant: String) {
        let max_turns = self.store.inner.max_turns;
        {
            let mut sessions = self.store.lock();
            if let Some(session) = sessions.get_mut(&self.id) {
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
        if let Some(session) = self.store.lock().get_mut(&self.id) {
            session.busy = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: ClientKey = ClientKey::V4([203, 0, 113, 7]);
    const OTHER: ClientKey = ClientKey::V4([198, 51, 100, 9]);

    fn store(max_turns: usize, max_sessions: usize) -> SessionStore {
        store_with(max_turns, max_sessions, 20)
    }

    fn store_with(max_turns: usize, max_sessions: usize, max_messages: u32) -> SessionStore {
        SessionStore::new(&SessionConfig {
            ttl_secs: 1800,
            max_turns,
            max_sessions,
            max_messages,
        })
        .unwrap()
    }

    /// Flip one hex digit at `at`.
    fn tamper(token: &str, at: usize) -> String {
        let mut chars: Vec<char> = token.chars().collect();
        chars[at] = if chars[at] == '0' { '1' } else { '0' };
        chars.into_iter().collect()
    }

    #[tokio::test]
    async fn tokens_are_random_and_forgeries_are_refused() {
        let s = store(6, 10);
        let a = s.create(ME).unwrap();
        let b = s.create(ME).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), TOKEN_LEN);
        assert!(is_lower_hex(&a, TOKEN_LEN));

        for bad in [
            "nope".to_owned(),
            "0".repeat(TOKEN_LEN),
            a.to_uppercase(),
            a[..TOKEN_LEN - 2].to_owned(),
            format!("{a}00"),
            tamper(&a, 0),                 // another session id
            tamper(&a, ID_BYTES * 2 + 15), // a later expiry
            tamper(&a, TOKEN_LEN - 1),     // the MAC itself
        ] {
            assert_eq!(
                s.begin(&bad, ME).unwrap_err(),
                SessionError::NotFound,
                "{bad}"
            );
        }
        // A token from another process (another key) is refused too.
        let other_store = store(6, 10);
        let foreign = other_store.create(ME).unwrap();
        assert_eq!(s.begin(&foreign, ME).unwrap_err(), SessionError::NotFound);
        s.begin(&a, ME).unwrap();
    }

    #[tokio::test]
    async fn tokens_only_work_for_the_client_they_were_issued_to() {
        let s = store(6, 10);
        let token = s.create(ME).unwrap();
        assert_eq!(s.begin(&token, OTHER).unwrap_err(), SessionError::NotFound);
        let v6: ClientKey = "2001:db8:5:6::1"
            .parse::<std::net::IpAddr>()
            .unwrap()
            .into();
        let v6_token = s.create(v6).unwrap();
        let neighbour: ClientKey = "2001:db8:5:6::ffff"
            .parse::<std::net::IpAddr>()
            .unwrap()
            .into();
        s.begin(&v6_token, neighbour).unwrap(); // same /64: a privacy address changed
    }

    #[tokio::test]
    async fn history_is_capped_at_max_turns() {
        let s = store(2, 10);
        let token = s.create(ME).unwrap();
        for i in 0..5 {
            let turn = s.begin(&token, ME).unwrap();
            assert!(turn.history().len() <= 2);
            turn.commit(format!("q{i}"), format!("a{i}"));
        }
        let turn = s.begin(&token, ME).unwrap();
        let users: Vec<_> = turn.history().iter().map(|t| t.user.as_str()).collect();
        assert_eq!(users, ["q3", "q4"], "oldest turns are dropped first");
    }

    #[tokio::test]
    async fn questions_per_session_are_capped() {
        let s = store_with(6, 10, 3);
        let token = s.create(ME).unwrap();
        for _ in 0..3 {
            drop(s.begin(&token, ME).unwrap()); // abandoned turns count too
        }
        assert_eq!(s.begin(&token, ME).unwrap_err(), SessionError::Exhausted);
        s.begin(&s.create(ME).unwrap(), ME).unwrap(); // a new session starts afresh
    }

    #[tokio::test]
    async fn one_chat_at_a_time_per_session() {
        let s = store(6, 10);
        let token = s.create(ME).unwrap();
        let first = s.begin(&token, ME).unwrap();
        assert_eq!(s.begin(&token, ME).unwrap_err(), SessionError::Busy);
        drop(first); // e.g. the client disconnected mid-stream
        let again = s.begin(&token, ME).unwrap();
        assert!(
            again.history().is_empty(),
            "an abandoned turn is not recorded"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn sessions_expire() {
        let s = store(6, 10);
        let token = s.create(ME).unwrap();
        s.begin(&token, ME).unwrap();
        tokio::time::advance(Duration::from_secs(1799)).await;
        s.begin(&token, ME).unwrap();
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(s.begin(&token, ME).unwrap_err(), SessionError::NotFound);

        s.create(ME).unwrap();
        tokio::time::advance(Duration::from_secs(1800)).await;
        assert_eq!(s.purge_expired(), 2);
        assert!(s.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn session_count_is_capped() {
        let s = store(6, 2);
        s.create(ME).unwrap();
        s.create(ME).unwrap();
        assert_eq!(s.create(ME).unwrap_err(), SessionError::Full);
        tokio::time::advance(Duration::from_secs(1800)).await;
        s.create(ME).unwrap(); // expired sessions make room
        assert_eq!(s.len(), 1);
    }
}
