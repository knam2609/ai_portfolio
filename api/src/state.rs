//! Shared state and startup checks.

use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::{info, warn};

use crate::config::Config;
use crate::llm::ollama::{OllamaClient, OllamaError};
use crate::rag::index::{Index, IndexError};
use crate::session::SessionStore;

/// How long a `/healthz` answer is reused, so polling it can't load Ollama.
const HEALTH_CACHE: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(transparent)]
    Ollama(#[from] OllamaError),
    #[error(transparent)]
    Index(#[from] IndexError),
}

#[derive(Debug)]
pub struct Shared {
    pub config: Config,
    pub ollama: OllamaClient,
    pub index: Index,
    pub sessions: SessionStore,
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
    pub fn new(config: Config, ollama: OllamaClient, index: Index) -> Self {
        let sessions = SessionStore::new(&config.sessions);
        Self(Arc::new(Shared {
            config,
            ollama,
            index,
            sessions,
            health: Mutex::new(None),
        }))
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

/// Check the models and the index, preload the chat model, and build the state.
/// Any mismatch is an error: the API refuses to start rather than run something it
/// wasn't configured for (docs/PLAN.md, "Generation").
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
    if let Err(e) = ollama.warm(&o.chat_model).await {
        warn!(error = %e, "could not preload the chat model; the first answer will be slow");
    }
    Ok(AppState::new(config, ollama, index))
}
