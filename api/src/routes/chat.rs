//! `POST /v1/chat`: answer one question as a Server-Sent Events stream.
//!
//! The body is `{"message": "..."}` and nothing else: no roles, no history (AGENTS.md
//! rule 4). The server adds the system prompt, the stored history and the retrieved
//! context. Events:
//! - `delta`   `{"text": "..."}`, repeated;
//! - `sources` `{"sources": [{"title": "...", "url": "/projects/<slug>"}]}`;
//! - `done`    `{}`;
//! - `error`   `{"message": "..."}`, which ends the stream instead of `sources`/`done`.
//!
//! Phase 3 puts the input guard before retrieval and the sentence-by-sentence output guard
//! between the model stream and the `delta` events.

use std::collections::VecDeque;
use std::convert::Infallible;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use tracing::{info, warn};

use crate::error::{ApiError, ApiJson};
use crate::llm::ollama::{ChatChunk, ChatStream};
use crate::prompt::{NO_MATCH_REPLY, build_messages, retrieval_query};
use crate::rag::index::{Hit, is_allowed_url, normalize};
use crate::routes::Bearer;
use crate::session::ActiveTurn;
use crate::state::AppState;
use crate::util::random_hex;

const STREAM_ERROR: &str = "The assistant stopped unexpectedly. Please try again.";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatRequest {
    pub message: String,
}

pub async fn chat(
    State(state): State<AppState>,
    Bearer(token): Bearer,
    ApiJson(request): ApiJson<ChatRequest>,
) -> Result<Response, ApiError> {
    let started = Instant::now();
    let turn = state.sessions.begin(&token)?;
    let question = request.message.trim().to_owned();
    if question.is_empty() {
        return Err(ApiError::BadRequest("message is empty"));
    }

    let o = &state.config.ollama;
    let r = &state.config.retrieval;
    let query = format!(
        "{}{}",
        state.index.query_prefix(),
        retrieval_query(turn.history(), &question)
    );
    let vector = state
        .ollama
        .embed(&o.embed_model, &query)
        .await
        .map_err(|e| {
            warn!(error = %e, "embedding failed");
            ApiError::Unavailable("the assistant is offline right now")
        })?;
    let vector = normalize(&vector).ok_or_else(|| {
        warn!("embedding was empty or not finite");
        ApiError::Internal
    })?;
    let retrieval = state
        .index
        .search(&vector, r.top_k, r.min_score)
        .ok_or_else(|| {
            warn!(
                got = vector.len(),
                want = state.index.dim(),
                "embedding size mismatch"
            );
            ApiError::Internal
        })?;

    if retrieval.hits.is_empty() {
        info!(outcome = "no_match", "chat");
        turn.commit(question, NO_MATCH_REPLY.to_owned());
        let events = [
            event("delta", json!({ "text": NO_MATCH_REPLY })),
            event("sources", json!({ "sources": [] })),
            event("done", json!({})),
        ];
        return Ok(sse(futures_util::stream::iter(events.map(Ok))));
    }

    let sources = sources(&retrieval.hits);
    let top_score = retrieval.hits[0].score;
    let nonce = random_hex(8).map_err(|_| ApiError::Internal)?;
    let messages = build_messages(
        turn.history(),
        &retrieval.context(),
        &question,
        &nonce,
        r.max_context_chars,
    );
    let upstream = state
        .ollama
        .chat_stream(&o.chat_model, &messages, &state.config.generation)
        .await
        .map_err(|e| {
            warn!(error = %e, "chat request failed");
            ApiError::Unavailable("the assistant is offline right now")
        })?;
    info!(hits = retrieval.hits.len(), top_score, "chat retrieval");

    Ok(sse(answer_stream(AnswerState {
        upstream,
        turn: Some(turn),
        question,
        answer: String::new(),
        sources,
        queue: VecDeque::new(),
        finished: false,
        started,
    })))
}

fn event(name: &str, data: Value) -> Event {
    Event::default().event(name).data(data.to_string())
}

fn sse<S>(stream: S) -> Response
where
    S: Stream<Item = Result<Event, Infallible>> + Send + 'static,
{
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// Source links for the widget: allowlisted site paths only (AGENTS.md rule 5), deduped,
/// best match first.
fn sources(hits: &[Hit<'_>]) -> Value {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for hit in hits {
        let c = hit.chunk;
        if is_allowed_url(&c.url) && !seen.contains(&c.url.as_str()) {
            seen.push(c.url.as_str());
            out.push(json!({ "title": c.title, "url": c.url }));
        }
    }
    json!({ "sources": out })
}

struct AnswerState {
    upstream: ChatStream,
    /// Committed to history only when the answer finishes. If the client disconnects,
    /// the stream is dropped, this is dropped, and the session is freed unchanged.
    turn: Option<ActiveTurn>,
    question: String,
    answer: String,
    sources: Value,
    queue: VecDeque<Event>,
    finished: bool,
    started: Instant,
}

fn answer_stream(state: AnswerState) -> impl Stream<Item = Result<Event, Infallible>> + Send {
    futures_util::stream::unfold(state, |mut st| async move {
        loop {
            if let Some(ev) = st.queue.pop_front() {
                return Some((Ok(ev), st));
            }
            if st.finished {
                return None;
            }
            match st.upstream.next().await {
                Some(Ok(ChatChunk::Delta(text))) => {
                    if !text.is_empty() {
                        st.answer.push_str(&text);
                        st.queue.push_back(event("delta", json!({ "text": text })));
                    }
                }
                Some(Ok(ChatChunk::Done {
                    reason,
                    prompt_tokens,
                    output_tokens,
                })) => {
                    st.finished = true;
                    info!(
                        outcome = "answered",
                        reason,
                        prompt_tokens,
                        output_tokens,
                        latency_ms = st.started.elapsed().as_millis() as u64,
                        "chat"
                    );
                    if let Some(turn) = st.turn.take() {
                        turn.commit(
                            std::mem::take(&mut st.question),
                            std::mem::take(&mut st.answer),
                        );
                    }
                    let sources = std::mem::take(&mut st.sources);
                    st.queue.push_back(event("sources", sources));
                    st.queue.push_back(event("done", json!({})));
                }
                Some(Err(e)) => {
                    st.finished = true;
                    warn!(error = %e, "chat stream failed");
                    st.queue
                        .push_back(event("error", json!({ "message": STREAM_ERROR })));
                }
                None => {
                    st.finished = true;
                    st.queue
                        .push_back(event("error", json!({ "message": STREAM_ERROR })));
                }
            }
        }
    })
}
