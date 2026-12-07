//! HTTP errors. Bodies are fixed JSON messages that never echo the request.

use axum::Json;
use axum::extract::FromRequest;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::session::SessionError;

/// Seconds a client is asked to wait after a 503 for load.
const OVERLOADED_RETRY_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiError {
    BadRequest(&'static str),
    /// The Turnstile check failed.
    Forbidden,
    PayloadTooLarge,
    UnsupportedMediaType,
    Unauthorized,
    /// This session already has an answer streaming.
    Busy,
    /// The per-client rate limit.
    RateLimited {
        retry_after_secs: u64,
    },
    /// The session has asked all the questions it may.
    ConversationLimit,
    /// Too many answers in progress or queued, or too many sessions.
    Overloaded,
    Timeout,
    Unavailable(&'static str),
    Internal,
}

impl ApiError {
    fn parts(self) -> (StatusCode, &'static str, &'static str) {
        match self {
            Self::BadRequest(msg) => (StatusCode::BAD_REQUEST, "bad_request", msg),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "the human check failed; reload the page and try again",
            ),
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "the request body is too large",
            ),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "send JSON with content-type: application/json",
            ),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "start a session first; it may have expired",
            ),
            Self::Busy => (
                StatusCode::CONFLICT,
                "busy",
                "wait for the current answer to finish",
            ),
            Self::RateLimited { .. } => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "too many requests; please slow down",
            ),
            Self::ConversationLimit => (
                StatusCode::TOO_MANY_REQUESTS,
                "conversation_limit",
                "this conversation has reached its question limit; start a new one",
            ),
            Self::Overloaded => (
                StatusCode::SERVICE_UNAVAILABLE,
                "overloaded",
                "the assistant is busy; try again in a minute",
            ),
            Self::Timeout => (
                StatusCode::SERVICE_UNAVAILABLE,
                "timeout",
                "the assistant took too long; try again",
            ),
            Self::Unavailable(msg) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable", msg),
            Self::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "something went wrong",
            ),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = self.parts();
        let mut response =
            (status, Json(json!({ "error": code, "message": message }))).into_response();
        let headers = response.headers_mut();
        match self {
            Self::Unauthorized => {
                headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            }
            Self::RateLimited { retry_after_secs } => {
                headers.insert(header::RETRY_AFTER, HeaderValue::from(retry_after_secs));
            }
            Self::Overloaded => {
                headers.insert(
                    header::RETRY_AFTER,
                    HeaderValue::from(OVERLOADED_RETRY_SECS),
                );
            }
            _ => {}
        }
        response
    }
}

impl From<SessionError> for ApiError {
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::NotFound => Self::Unauthorized,
            SessionError::Busy => Self::Busy,
            SessionError::Full => Self::Overloaded,
            SessionError::Exhausted => Self::ConversationLimit,
            SessionError::Random => Self::Internal,
        }
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            return Self::PayloadTooLarge;
        }
        match rejection {
            JsonRejection::MissingJsonContentType(_) => Self::UnsupportedMediaType,
            // Includes unknown fields such as "role" or "history" (AGENTS.md rule 4).
            _ => Self::BadRequest("the body is not the JSON this endpoint expects"),
        }
    }
}

/// `axum::Json`, but with `ApiError` as the rejection so bad bodies get the same JSON
/// error shape as everything else.
#[derive(Debug, FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct ApiJson<T>(pub T);
