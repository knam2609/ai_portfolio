//! Shared state and startup checks.

use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::{info, warn};

use crate::audit::{AuditError, AuditLog};
use crate::config::Config;
use crate::guard::limits::{GenerationGate, RateLimiter};
use crate::guard::output::{GuardError, OutputGuard};
use crate::guard::turnstile::{Turnstile, TurnstileError};
use crate::llm::ollama::{OllamaClient, OllamaError};
use crate::rag::index::{Index, IndexError};
use crate::secrets::{SecretError, read_hex_key, read_turnstile_secret};
use crate::session::{SessionError, SessionStore};

/// How long a `/healthz` answer is reused, so polling it can't load Ollama.
const HEALTH_CACHE: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(transparent)]
    Ollama(#[from] OllamaError),
    #[error(transparent)]
    Index(#[from] IndexError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Guard(#[from] GuardError),
    #[error(transparent)]
    Audit(#[from] AuditError),
    #[error(transparent)]
    Turnstile(#[from] TurnstileError),
    #[error("cannot start sessions: {0}")]
    Session(#[from] SessionError),
}

#[derive(Debug)]
pub struct Shared {
    pub config: Config,
    pub ollama: OllamaClient,
    pub index: Index,
    pub sessions: SessionStore,
    pub turnstile: Turnstile,
    pub guard: OutputGuard,
    pub audit: AuditLog,
    pub gate: GenerationGate,
    pub session_limiter: RateLimiter,
    pub chat_limiter: RateLimiter,
    health: Mutex<Option<(Instant, bool)>>,
}

#[derive(Debug, Clone)]
pub struct AppState(Arc<Shared>);

impl Deref for AppState {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.0
    }
}

impl AppState {
    /// Build the state: read the secret files, the denylist and the audit log the config
    /// names. Fails if any secret file can be read by others (AGENTS.md rule 7).
    pub fn new(config: Config, ollama: OllamaClient, index: Index) -> Result<Self, StartupError> {
        let turnstile_secret = read_turnstile_secret(&config.turnstile.secret_file)?;
        let ip_key = read_hex_key(&config.audit.ip_key_file)?;
        let turnstile = Turnstile::new(&config.turnstile, &turnstile_secret)?;
        let guard = OutputGuard::load(&config.guard)?;
        let audit = AuditLog::open(&config.audit.db, ip_key, config.audit.retention_days)?;
        let sessions = SessionStore::new(&config.sessions)?;
        let l = &config.limits;
        let gate = GenerationGate::new(l.max_concurrent, l.max_queued);
        let session_limiter =
            RateLimiter::new(l.session_burst, Duration::from_secs(l.session_refill_secs));
        let chat_limiter = RateLimiter::new(l.chat_burst, Duration::from_secs(l.chat_refill_secs));
        if config.guard.denylist_file.is_none() {
            warn!("no denylist configured; the output guard checks the canary and contacts only");
        }
        info!(
            denylist_terms = guard.terms(),
            production = config.is_production(),
            "guards ready"
        );
        Ok(Self(Arc::new(Shared {
            config,
            ollama,
            index,
            sessions,
            turnstile,
            guard,
            audit,
            gate,
            session_limiter,
            chat_limiter,
            health: Mutex::new(None),
        })))
    }

    /// True if the pinned chat model is loaded in Ollama. Cached for a few seconds.
    pub async fn model_ready(&self) -> bool {
        let mut cache = self.health.lock().await;
        if let Some((at, ready)) = *cache
            && at.elapsed() < HEALTH_CACHE
        {
            return ready;
        }
        let o = &self.config.ollama;
        let ready = self
            .ollama
            .is_loaded(&o.chat_model, &o.chat_digest)
            .await
            .unwrap_or(false);
        *cache = Some((Instant::now(), ready));
        ready
    }
}

/// Check the models and the index, load the secrets and guards, preload the chat model,
/// and build the state. Any mismatch is an error: the API refuses to start rather than
/// run something it wasn't configured for (docs/PLAN.md, "Generation").
pub async fn startup(config: Config) -> Result<AppState, StartupError> {
    let ollama = OllamaClient::new(&config.ollama)?;
    let o = &config.ollama;
    ollama
        .verify_models(&[
            (o.chat_model.as_str(), o.chat_digest.as_str()),
            (o.embed_model.as_str(), o.embed_digest.as_str()),
        ])
        .await?;
    let r = &config.retrieval;
    let index = Index::load(
        &r.index,
        r.index_sha256.as_deref(),
        &o.embed_model,
        &o.embed_digest,
    )?;
    info!(
        chunks = index.len(),
        dim = index.dim(),
        sources_sha256 = index.sources_sha256(),
        "index loaded"
    );
    let chat_model = o.chat_model.clone();
    let state = AppState::new(config, ollama, index)?;
    if let Err(e) = state.ollama.warm(&chat_model).await {
        warn!(error = %e, "could not preload the chat model; the first answer will be slow");
    }
    Ok(state)
}
