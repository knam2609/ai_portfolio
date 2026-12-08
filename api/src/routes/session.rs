//! `POST /v1/session`: pass the Turnstile check, get a token for `/v1/chat`.
//!
//! The body is `{"turnstile": "<token from the widget>"}`. The session token that comes
//! back is bound to the caller's address (see session.rs) and sent as a Bearer header.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::client::ClientIp;
use crate::error::{ApiError, ApiJson};
use crate::guard::turnstile::TurnstileError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRequest {
    pub turnstile: String,
}

#[derive(Debug, Serialize)]
pub struct SessionReply {
    pub token: String,
    pub expires_in: u64,
    pub max_messages: u32,
}

pub async fn create(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(request): ApiJson<SessionRequest>,
) -> Result<Json<SessionReply>, ApiError> {
    state
        .turnstile
        .verify(&request.turnstile, ip)
        .await
        .map_err(|e| match e {
            TurnstileError::Rejected(reason) => {
                info!(%reason, "turnstile check failed");
                ApiError::Forbidden
            }
            TurnstileError::Unavailable(reason) => {
                warn!(%reason, "turnstile siteverify unavailable");
                ApiError::Unavailable("the human check is unavailable; try again shortly")
            }
        })?;
    let token = state.sessions.create(ip.into())?;
    Ok(Json(SessionReply {
        token,
        expires_in: state.sessions.ttl().as_secs(),
        max_messages: state.sessions.max_messages(),
    }))
}
