//! `GET /healthz`: is the API up, and is the chat model loaded?
//! The site shows its offline FAQ when this fails (docs/PLAN.md, "Offline fallback").

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct Health {
    pub ok: bool,
    pub model_ready: bool,
}

pub async fn healthz(State(state): State<AppState>) -> Json<Health> {
    Json(Health {
        ok: true,
        model_ready: state.model_ready().await,
    })
}
