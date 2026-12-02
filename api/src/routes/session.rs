//! `POST /v1/session`: start a conversation and get a token for `/v1/chat`.
//! Phase 3 adds the Turnstile check and signs the token.

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct SessionReply {
    pub token: String,
    pub expires_in: u64,
}

pub async fn create(State(state): State<AppState>) -> Result<Json<SessionReply>, ApiError> {
    let token = state.sessions.create()?;
    Ok(Json(SessionReply {
        token,
        expires_in: state.sessions.ttl().as_secs(),
    }))
}
