//! Chat API for the portfolio site. See docs/PLAN.md ("Chat API: Rust/Axum design").
//!
//! The model only ever sees public information and gets no tools (AGENTS.md rules 1-2).
//! This crate is the only part of the system the internet can reach, through the
//! Cloudflare Tunnel; it listens on loopback only (rule 6).
#![forbid(unsafe_code)]

pub mod config;
pub mod error;
pub mod llm;
pub mod prompt;
pub mod rag;
pub mod routes;
pub mod session;
pub mod state;
mod util;

use axum::Router;
use axum::routing::{get, post};
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing::Level;

pub use state::{AppState, StartupError, startup};

/// The HTTP routes. Request logs carry method, path and status only: no headers, bodies
/// or addresses (AGENTS.md rule 8).
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(routes::health::healthz))
        .route("/v1/session", post(routes::session::create))
        .route("/v1/chat", post(routes::chat::chat))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state)
}
