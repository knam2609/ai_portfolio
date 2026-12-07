//! `POST /v1/chat`: answer one question as a Server-Sent Events stream.
//!
//! The body is `{"message": "..."}` and nothing else: no roles, no history (AGENTS.md
//! rule 4). The server adds the system prompt, the stored history and the retrieved
//! context. Events:
//! - `delta`   `{"text": "..."}`, repeated: text the output guard has cleared;
//! - `replace` `{"text": "..."}`: the output guard stopped the answer; show this text
//!   *instead of* everything received so far (it is followed by `sources` and `done`);
//! - `sources` `{"sources": [{"title": "...", "url": "/projects/<slug>"}]}`, empty for
//!   refusals;
//! - `done`    `{}`;
//! - `error`   `{"message": "..."}`, which ends the stream instead of `sources`/`done`.
//!
//! Order of checks: rate limit (middleware), session token, input guard, generation
//! gate, then retrieval and the model. The model's text goes through the output guard
//! before any of it is sent, the whole stream has a time limit, and every question that
//! passes the input guard gets an audit row.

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

use crate::audit::{Outcome, Pending};
use crate::client::{ClientIp, ClientKey};
use crate::error::{ApiError, ApiJson};
use crate::guard::input::{InputError, clean_message};
use crate::guard::limits::GenerationPermit;
use crate::guard::output::{FALLBACK, Hit, Releaser};
use crate::llm::ollama::{ChatChunk, ChatStream};
use crate::prompt::{NO_MATCH_REPLY, REFUSAL_PREFIX, build_messages, retrieval_query};
use crate::rag::index::{Hit as SearchHit, is_allowed_url, normalize};
use crate::routes::Bearer;
use crate::session::ActiveTurn;
use crate::state::AppState;
use crate::util::random_hex;

const STREAM_ERROR: &str = "The assistant stopped unexpectedly. Please try again.";
const STREAM_TIMEOUT: &str = "The answer took too long. Please try a shorter question.";
const OFFLINE: &str = "the assistant is offline right now";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatRequest {
    pub message: String,
}

pub async fn chat(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Bearer(token): Bearer,
    ApiJson(request): ApiJson<ChatRequest>,
) -> Result<Response, ApiError> {
    let client = ClientKey::from(ip);
    let turn = state.sessions.begin(&token, client)?;
    let question = clean_message(&request.message).map_err(|e| match e {
        InputError::Empty => ApiError::BadRequest("message is empty"),
        InputError::TooLong => {
            ApiError::BadRequest("message is too long (1000 characters at most)")
        }
    })?;
    let audit = state.audit.pending(turn.session_id(), client, &question);

    let Ok(permit) = state.gate.enter().await else {
        warn!("generation queue full");
        audit.finish(Outcome::Busy, "", None);
        return Err(ApiError::Overloaded);
    };

    let o = &state.config.ollama;
    let r = &state.config.retrieval;
    let query = format!(
        "{}{}",
        state.index.query_prefix(),
        retrieval_query(turn.history(), &question)
    );
    let vector = match state.ollama.embed(&o.embed_model, &query).await {
        Ok(v) => v,
        Err(e) => {
            warn!(error = %e, "embedding failed");
            audit.finish(Outcome::Error, "", None);
            return Err(ApiError::Unavailable(OFFLINE));
        }
    };
    let Some(vector) = normalize(&vector) else {
        warn!("embedding was empty or not finite");
        audit.finish(Outcome::Error, "", None);
        return Err(ApiError::Internal);
    };
    let Some(retrieval) = state.index.search(&vector, r.top_k, r.min_score) else {
        warn!(
            got = vector.len(),
            want = state.index.dim(),
            "embedding size mismatch"
        );
        audit.finish(Outcome::Error, "", None);
        return Err(ApiError::Internal);
    };

    if retrieval.hits.is_empty() {
        info!(outcome = "no_match", "chat");
        turn.commit(question, NO_MATCH_REPLY.to_owned());
        audit.finish(Outcome::NoMatch, NO_MATCH_REPLY, None);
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
    let upstream = match state
        .ollama
        .chat_stream(&o.chat_model, &messages, &state.config.generation)
        .await
    {
        Ok(stream) => stream,
        Err(e) => {
            warn!(error = %e, "chat request failed");
            audit.finish(Outcome::Error, "", None);
            return Err(ApiError::Unavailable(OFFLINE));
        }
    };
    info!(hits = retrieval.hits.len(), top_score, "chat retrieval");

    let deadline = Instant::now() + state.config.limits.stream_timeout();
    Ok(sse(answer_stream(AnswerState {
        state: state.clone(),
        upstream: Some(upstream),
        turn: Some(turn),
        audit: Some(audit),
        permit: Some(permit),
        question,
        releaser: Releaser::default(),
        sources,
        queue: VecDeque::new(),
        finished: false,
        deadline,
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
fn sources(hits: &[SearchHit<'_>]) -> Value {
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
    state: AppState,
    /// Set to `None` to cut the model off (dropping the response closes the connection,
    /// and Ollama stops generating).
    upstream: Option<ChatStream>,
    /// Committed to history only when the answer finishes. If the client disconnects,
    /// the stream is dropped, this is dropped, and the session is freed unchanged.
    turn: Option<ActiveTurn>,
    /// Written when the answer ends; if the client disconnects first, dropping it writes
    /// the record as cancelled.
    audit: Option<Pending>,
    /// The generation slot, held until the answer ends.
    permit: Option<GenerationPermit>,
    question: String,
    releaser: Releaser,
    sources: Value,
    queue: VecDeque<Event>,
    finished: bool,
    deadline: Instant,
}

impl AnswerState {
    /// End the stream: stop the model and free the generation slot.
    fn end(&mut self) {
        self.finished = true;
        self.upstream = None;
        self.permit = None;
    }

    fn finish_answer(&mut self, reason: &str, tokens: (u64, u64)) {
        match self.releaser.finish(&self.state.guard) {
            Ok(rest) => {
                if let Some(text) = rest {
                    self.queue
                        .push_back(event("delta", json!({ "text": text })));
                }
                self.end();
                let answer = self.releaser.text().to_owned();
                let outcome = if answer.trim_start().starts_with(REFUSAL_PREFIX) {
                    Outcome::Refused
                } else {
                    Outcome::Answered
                };
                info!(
                    outcome = outcome.as_str(),
                    reason,
                    prompt_tokens = tokens.0,
                    output_tokens = tokens.1,
                    "chat"
                );
                if let Some(audit) = self.audit.take() {
                    audit.finish(outcome, &answer, Some(tokens));
                }
                if let Some(turn) = self.turn.take() {
                    turn.commit(std::mem::take(&mut self.question), answer);
                }
                // A refusal isn't based on the retrieved pages, so it links to none.
                let sources = if outcome == Outcome::Refused {
                    json!({ "sources": [] })
                } else {
                    std::mem::take(&mut self.sources)
                };
                self.queue.push_back(event("sources", sources));
                self.queue.push_back(event("done", json!({})));
            }
            Err(hit) => self.blocked(hit),
        }
    }

    /// The output guard stopped the answer: cut the model off and replace what was sent.
    /// History and the audit log get the fallback, never the blocked text.
    fn blocked(&mut self, hit: Hit) {
        self.end();
        warn!(guard = hit.as_str(), "output guard replaced an answer");
        let outcome = if hit == Hit::Canary {
            Outcome::Canary
        } else {
            Outcome::Guard
        };
        if let Some(audit) = self.audit.take() {
            audit.finish(outcome, FALLBACK, None);
        }
        if let Some(turn) = self.turn.take() {
            turn.commit(std::mem::take(&mut self.question), FALLBACK.to_owned());
        }
        self.queue
            .push_back(event("replace", json!({ "text": FALLBACK })));
        self.queue
            .push_back(event("sources", json!({ "sources": [] })));
        self.queue.push_back(event("done", json!({})));
    }

    /// The stream failed or ran out of time. Nothing is remembered.
    fn failed(&mut self, message: &str) {
        self.end();
        if let Some(audit) = self.audit.take() {
            audit.finish(Outcome::Error, self.releaser.text(), None);
        }
        self.turn = None;
        self.queue
            .push_back(event("error", json!({ "message": message })));
    }
}

impl Drop for AnswerState {
    /// The visitor left mid-answer: the audit record (written as cancelled when it drops
    /// right after this) keeps what the model had written. All of it passed the guard.
    fn drop(&mut self) {
        if let Some(audit) = self.audit.as_mut() {
            audit.set_partial_answer(self.releaser.text());
        }
    }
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
            let Some(upstream) = st.upstream.as_mut() else {
                st.failed(STREAM_ERROR);
                continue;
            };
            let next = tokio::time::timeout_at(st.deadline, upstream.next()).await;
            match next {
                Err(_elapsed) => {
                    warn!("chat stream ran past its time limit");
                    st.failed(STREAM_TIMEOUT);
                }
                Ok(Some(Ok(ChatChunk::Delta(text)))) => {
                    match st.releaser.push(&st.state.guard, &text) {
                        Ok(Some(clear)) => {
                            st.queue.push_back(event("delta", json!({ "text": clear })));
                        }
                        Ok(None) => {}
                        Err(hit) => st.blocked(hit),
                    }
                }
                Ok(Some(Ok(ChatChunk::Done {
                    reason,
                    prompt_tokens,
                    output_tokens,
                }))) => st.finish_answer(&reason, (prompt_tokens, output_tokens)),
                Ok(Some(Err(e))) => {
                    warn!(error = %e, "chat stream failed");
                    st.failed(STREAM_ERROR);
                }
                Ok(None) => st.failed(STREAM_ERROR),
            }
        }
    })
}
