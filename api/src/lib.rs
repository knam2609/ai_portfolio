//! Chat API for the portfolio site. See docs/PLAN.md ("Chat API: Rust/Axum design").
//!
//! The model only ever sees public information and gets no tools (AGENTS.md rules 1-2).
//! This crate is the only part of the system the internet can reach, through the
//! Cloudflare Tunnel; it listens on loopback only (rule 6).
#![forbid(unsafe_code)]

pub mod audit;
pub mod client;
pub mod config;
pub mod error;
pub mod guard;
pub mod llm;
pub mod prompt;
pub mod rag;
pub mod routes;
pub mod secrets;
pub mod session;
pub mod state;
mod util;

use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, MatchedPath, Request};
use axum::http::{HeaderName, HeaderValue, Method, header};
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::guard::limits::{rate_limit, request_timeout};

pub use state::{AppState, StartupError, startup};

/// Largest request body accepted (docs/PLAN.md, "Input guard"). A message is at most
/// 1,000 characters, and a Turnstile token at most 2,048.
pub const MAX_BODY_BYTES: usize = 4 * 1024;

/// Headers on every response, errors included. The API serves JSON and event streams
/// only, so the CSP forbids everything and Permissions-Policy only matters if a browser
/// ever shows a reply as a page. HSTS matters only once Cloudflare serves the API
/// over https (browsers ignore it on plain http, as in development).
const SECURITY_HEADERS: [(HeaderName, &str); 6] = [
    (
        header::STRICT_TRANSPORT_SECURITY,
        "max-age=63072000; includeSubDomains",
    ),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::CACHE_CONTROL, "no-store"),
    (header::REFERRER_POLICY, "no-referrer"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; frame-ancestors 'none'",
    ),
    (
        HeaderName::from_static("permissions-policy"),
        "camera=(), geolocation=(), microphone=(), payment=(), usb=()",
    ),
];

/// The HTTP routes. From the outside in: security headers, CORS, request logging, the
/// request timeout, the body limit, then per-route rate limits. Request logs carry
/// method, matched route and status only: no query strings, headers, bodies or
/// addresses (AGENTS.md rule 8).
pub fn router(state: AppState) -> Router {
    let limits = &state.config.limits;
    let session_limit = from_fn_with_state(state.session_limiter.clone(), rate_limit);
    let chat_limit = from_fn_with_state(state.chat_limiter.clone(), rate_limit);
    let mut router = Router::new()
        .route("/healthz", get(routes::health::healthz))
        .route(
            "/v1/session",
            post(routes::session::create).layer(session_limit),
        )
        .route("/v1/chat", post(routes::chat::chat).layer(chat_limit))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(from_fn_with_state(
            limits.request_timeout(),
            request_timeout,
        ))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(cors(&state.config.server.allowed_origins));
    for (name, value) in SECURITY_HEADERS {
        router = router.layer(SetResponseHeaderLayer::overriding(
            name,
            HeaderValue::from_static(value),
        ));
    }
    router.with_state(state)
}

/// The span request logs are written in. It names the route that matched (such as
/// `/v1/chat`), never the URL the visitor sent: a query string or an unknown path is
/// visitor-chosen text, and logs keep none of it (AGENTS.md rule 8).
fn request_span(request: &Request) -> tracing::Span {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("(no route)", MatchedPath::as_str);
    tracing::info_span!("request", method = %request.method(), route = %route)
}

/// CORS (docs/PLAN.md, "CORS and headers"): only the configured origins, GET and POST,
/// `content-type` and `authorization` headers, no credentials. Requests from other
/// origins get no CORS headers, so browsers won't let their pages read the reply.
fn cors(origins: &[String]) -> CorsLayer {
    let origins: Vec<HeaderValue> = origins
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .expose_headers([header::RETRY_AFTER])
        .max_age(Duration::from_secs(600))
}
