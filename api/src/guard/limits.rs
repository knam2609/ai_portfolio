//! Abuse limits (docs/PLAN.md, "Limits"; OWASP LLM10, unbounded consumption).
//!
//! - `RateLimiter`: per-client rate limit (GCRA, a token bucket kept as one timestamp
//!   per client). Clients are keyed by `ClientKey`, so an IPv6 /64 counts as one client.
//! - `GenerationGate`: at most `max_concurrent` answers are generated at once and
//!   `max_queued` more may wait; anything beyond that gets 503 at once.
//! - `request_timeout`: a request must produce its response (for a chat, the start of
//!   the stream) within the time limit, or it gets 503.
//!
//! The Cloudflare edge applies its own rate limit in front of these (docs/PLAN.md,
//! "Infra"); these are the ones that still hold if that is misconfigured.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tracing::warn;

use crate::client::{ClientKey, client_ip};
use crate::error::ApiError;

/// Clients tracked at once. If this many are all active, new clients are refused until
/// some go quiet: memory stays bounded under a flood from many addresses.
const MAX_CLIENTS: usize = 100_000;

#[derive(Debug)]
struct Limiter {
    /// When each client's bucket will be full again ("theoretical arrival time").
    clients: Mutex<HashMap<ClientKey, Instant>>,
    interval: Duration,
    tolerance: Duration,
    max_clients: usize,
}

#[derive(Debug, Clone)]
pub struct RateLimiter(Arc<Limiter>);

impl RateLimiter {
    /// A bucket of `burst` requests that refills one every `refill`.
    pub fn new(burst: u32, refill: Duration) -> Self {
        Self::with_capacity(burst, refill, MAX_CLIENTS)
    }

    fn with_capacity(burst: u32, refill: Duration, max_clients: usize) -> Self {
        Self(Arc::new(Limiter {
            clients: Mutex::new(HashMap::new()),
            interval: refill,
            tolerance: refill * burst.saturating_sub(1),
            max_clients,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<ClientKey, Instant>> {
        self.0
            .clients
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Take one request from `client`'s bucket, or say how long until one is free.
    pub fn check(&self, client: ClientKey) -> Result<(), Duration> {
        let l = &self.0;
        let now = Instant::now();
        let mut clients = self.lock();
        if !clients.contains_key(&client) && clients.len() >= l.max_clients {
            clients.retain(|_, tat| *tat > now);
            if clients.len() >= l.max_clients {
                return Err(l.interval);
            }
        }
        let tat = clients.get(&client).copied().unwrap_or(now).max(now);
        let ahead = tat - now;
        if ahead > l.tolerance {
            return Err(ahead - l.tolerance);
        }
        clients.insert(client, tat + l.interval);
        Ok(())
    }

    /// Forget clients whose bucket is full again; returns how many.
    pub fn sweep(&self) -> usize {
        let now = Instant::now();
        let mut clients = self.lock();
        let before = clients.len();
        clients.retain(|_, tat| *tat > now);
        before - clients.len()
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }
}

/// Middleware: refuse with 429 and `Retry-After` when the caller's bucket is empty.
pub async fn rate_limit(
    State(limiter): State<RateLimiter>,
    request: Request,
    next: Next,
) -> Response {
    let Some(ip) = client_ip(request.headers(), request.extensions()) else {
        return ApiError::BadRequest("cannot tell the client address").into_response();
    };
    match limiter.check(ClientKey::from(ip)) {
        Ok(()) => next.run(request).await,
        Err(wait) => {
            warn!(path = request.uri().path(), "rate limited");
            let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
            ApiError::RateLimited {
                retry_after_secs: secs.max(1),
            }
            .into_response()
        }
    }
}

/// Middleware: give up with 503 if the response hasn't started within `limit`.
pub async fn request_timeout(
    State(limit): State<Duration>,
    request: Request,
    next: Next,
) -> Response {
    match tokio::time::timeout(limit, next.run(request)).await {
        Ok(response) => response,
        Err(_) => {
            warn!("request timed out");
            ApiError::Timeout.into_response()
        }
    }
}

/// Caps answers generated at once, with a bounded queue in front.
#[derive(Debug, Clone)]
pub struct GenerationGate {
    running: Arc<Semaphore>,
    admitted: Arc<Semaphore>,
}

/// Held while an answer is generated (including while it streams). Dropping it frees
/// the slot.
#[derive(Debug)]
pub struct GenerationPermit {
    _running: OwnedSemaphorePermit,
    _admitted: OwnedSemaphorePermit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("too many answers are being generated or waiting")]
pub struct Overloaded;

impl GenerationGate {
    pub fn new(max_concurrent: usize, max_queued: usize) -> Self {
        Self {
            running: Arc::new(Semaphore::new(max_concurrent)),
            admitted: Arc::new(Semaphore::new(max_concurrent + max_queued)),
        }
    }

    /// Join the queue (or fail at once if it is full), then wait for a free slot.
    pub async fn enter(&self) -> Result<GenerationPermit, Overloaded> {
        let admitted = self
            .admitted
            .clone()
            .try_acquire_owned()
            .map_err(|_| Overloaded)?;
        let running = self
            .running
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Overloaded)?;
        Ok(GenerationPermit {
            _running: running,
            _admitted: admitted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(last: u8) -> ClientKey {
        ClientKey::V4([203, 0, 113, last])
    }

    #[tokio::test(start_paused = true)]
    async fn allows_a_burst_then_one_per_interval() {
        let limiter = RateLimiter::new(3, Duration::from_secs(10));
        for _ in 0..3 {
            limiter.check(key(1)).unwrap();
        }
        assert_eq!(limiter.check(key(1)), Err(Duration::from_secs(10)));
        limiter.check(key(2)).unwrap(); // other clients are unaffected

        tokio::time::advance(Duration::from_secs(4)).await;
        assert_eq!(limiter.check(key(1)), Err(Duration::from_secs(6)));
        tokio::time::advance(Duration::from_secs(6)).await;
        limiter.check(key(1)).unwrap();
        assert!(limiter.check(key(1)).is_err(), "one per interval");

        // After a quiet spell the whole burst is back, and the client can be forgotten.
        tokio::time::advance(Duration::from_secs(30)).await;
        assert_eq!(limiter.sweep(), 2);
        for _ in 0..3 {
            limiter.check(key(1)).unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn ipv6_neighbours_share_a_bucket() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let a: std::net::IpAddr = "2001:db8:0:1::a".parse().unwrap();
        let b: std::net::IpAddr = "2001:db8:0:1::b".parse().unwrap();
        limiter.check(a.into()).unwrap();
        assert!(limiter.check(b.into()).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn memory_is_bounded_and_fails_closed() {
        let limiter = RateLimiter::with_capacity(1, Duration::from_secs(60), 2);
        limiter.check(key(1)).unwrap();
        limiter.check(key(2)).unwrap();
        assert!(
            limiter.check(key(3)).is_err(),
            "table full of active clients"
        );
        assert_eq!(limiter.len(), 2);
        tokio::time::advance(Duration::from_secs(60)).await;
        limiter.check(key(3)).unwrap(); // quiet clients make room
    }

    #[tokio::test]
    async fn gate_runs_some_queues_some_and_refuses_the_rest() {
        let gate = GenerationGate::new(2, 1);
        let a = gate.enter().await.unwrap();
        let _b = gate.enter().await.unwrap();

        // The third waits for a slot...
        let waiting = {
            let gate = gate.clone();
            tokio::spawn(async move { gate.enter().await })
        };
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        // ...and with the queue full, the fourth is refused at once.
        assert_eq!(gate.enter().await.unwrap_err(), Overloaded);

        drop(a);
        let c = waiting.await.unwrap().unwrap();
        drop(c);
        gate.enter().await.unwrap();
    }
}
