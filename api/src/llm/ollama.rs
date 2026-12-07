//! Client for the local Ollama server (docs/PLAN.md, "Generation").
//!
//! Ollama listens on loopback only (AGENTS.md rule 6), and the client refuses any other
//! address. It also ignores proxy settings and doesn't follow redirects, so a stray
//! `HTTP_PROXY` or a redirect can't send prompts anywhere else.
//!
//! The model gets no tools (AGENTS.md rule 2): chat requests carry only messages and
//! sampling options, never a `tools` field.

use std::collections::VecDeque;
use std::pin::Pin;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::{GenerationConfig, OllamaConfig, loopback_http_url};
use crate::util::install_crypto_provider;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest gap allowed between reads, so a stuck generation can't hold a request open.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const SHORT_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest NDJSON line accepted from Ollama. Real lines are a few hundred bytes.
const MAX_LINE: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum OllamaError {
    #[error("ollama url rejected: {0}")]
    Url(String),
    #[error("ollama request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("ollama returned HTTP {status}: {message}")]
    Status { status: u16, message: String },
    #[error("ollama sent an unexpected response: {0}")]
    Decode(String),
    #[error("ollama model {0:?} is not installed")]
    ModelMissing(String),
    #[error("ollama model {model:?} has digest {actual}, but config pins {expected}")]
    DigestMismatch {
        model: String,
        expected: String,
        actual: String,
    },
}

/// A role the server assigns. Clients can't send roles at all (AGENTS.md rule 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

/// One item from a chat stream.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatChunk {
    Delta(String),
    Done {
        reason: String,
        prompt_tokens: u64,
        output_tokens: u64,
    },
}

pub type ChatStream = Pin<Box<dyn Stream<Item = Result<ChatChunk, OllamaError>> + Send>>;

#[derive(Debug, Clone)]
pub struct OllamaClient {
    http: reqwest::Client,
    base: Url,
    embed_timeout: Duration,
}

#[derive(Debug, Deserialize)]
struct ModelList {
    #[serde(default)]
    models: Vec<ModelEntry>,
}

#[derive(Debug, Deserialize)]
struct ModelEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    digest: String,
}

impl ModelEntry {
    fn is(&self, wanted: &str) -> bool {
        self.name == wanted || self.model == wanted
    }
}

#[derive(Debug, Deserialize)]
struct EmbedReply {
    embeddings: Vec<Vec<f32>>,
}

#[derive(Debug, Deserialize)]
struct ChatLine {
    #[serde(default)]
    message: Option<ChatLineMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    done_reason: Option<String>,
    #[serde(default)]
    prompt_eval_count: u64,
    #[serde(default)]
    eval_count: u64,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatLineMessage {
    #[serde(default)]
    content: String,
}

impl OllamaClient {
    pub fn new(config: &OllamaConfig) -> Result<Self, OllamaError> {
        let base = loopback_http_url(&config.url).map_err(OllamaError::Url)?;
        install_crypto_provider();
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .user_agent("portfolio-api")
            .build()?;
        Ok(Self {
            http,
            base,
            embed_timeout: config.embed_timeout(),
        })
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(path);
        url
    }

    /// Send a request and turn a non-2xx answer into `OllamaError::Status`.
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, OllamaError> {
        let response = request.send().await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        // Ollama errors look like {"error": "..."}; they never echo the prompt.
        let body = response.text().await.unwrap_or_default();
        let message = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
            .unwrap_or_else(|| "no error message".into());
        Err(OllamaError::Status {
            status: status.as_u16(),
            message: truncate(&message, 200),
        })
    }

    /// Check that each (model, digest) pair is installed with exactly that digest.
    /// Called at startup: the API refuses to run a model it wasn't configured for.
    pub async fn verify_models(&self, pins: &[(&str, &str)]) -> Result<(), OllamaError> {
        let request = self.http.get(self.url("/api/tags")).timeout(SHORT_TIMEOUT);
        let list: ModelList = self.send(request).await?.json().await?;
        for (model, expected) in pins {
            let entry = list
                .models
                .iter()
                .find(|m| m.is(model))
                .ok_or_else(|| OllamaError::ModelMissing((*model).to_owned()))?;
            if entry.digest != *expected {
                return Err(OllamaError::DigestMismatch {
                    model: (*model).to_owned(),
                    expected: (*expected).to_owned(),
                    actual: entry.digest.clone(),
                });
            }
        }
        Ok(())
    }

    /// True if `model` is loaded in memory with digest `digest` (`/api/ps`).
    pub async fn is_loaded(&self, model: &str, digest: &str) -> Result<bool, OllamaError> {
        let request = self.http.get(self.url("/api/ps")).timeout(SHORT_TIMEOUT);
        let list: ModelList = self.send(request).await?.json().await?;
        Ok(list
            .models
            .iter()
            .any(|m| m.is(model) && m.digest == digest))
    }

    /// Load a chat model and keep it in memory (an empty chat loads without generating).
    pub async fn warm(&self, model: &str) -> Result<(), OllamaError> {
        let body = json!({ "model": model, "messages": [], "keep_alive": -1 });
        let request = self.http.post(self.url("/api/chat")).json(&body);
        self.send(request).await?;
        Ok(())
    }

    /// Embed one text. The caller adds the model's prefix ("search_query: ").
    pub async fn embed(&self, model: &str, input: &str) -> Result<Vec<f32>, OllamaError> {
        let body = json!({ "model": model, "input": input, "keep_alive": -1 });
        let request = self
            .http
            .post(self.url("/api/embed"))
            .timeout(self.embed_timeout)
            .json(&body);
        let reply: EmbedReply = self.send(request).await?.json().await?;
        let mut embeddings = reply.embeddings;
        if embeddings.len() != 1 {
            return Err(OllamaError::Decode(format!(
                "expected 1 embedding, got {}",
                embeddings.len()
            )));
        }
        Ok(embeddings.remove(0))
    }

    /// Start a streaming chat. Errors before the first byte come back here; errors after
    /// it arrive as stream items. Dropping the stream closes the connection, and Ollama
    /// stops generating.
    pub async fn chat_stream(
        &self,
        model: &str,
        messages: &[ChatMessage],
        options: &GenerationConfig,
    ) -> Result<ChatStream, OllamaError> {
        let body = chat_body(model, messages, options);
        let request = self.http.post(self.url("/api/chat")).json(&body);
        let response = self.send(request).await?;
        Ok(decode_chat_stream(response.bytes_stream()))
    }
}

/// The JSON body for `/api/chat`. Kept separate so tests can check it.
pub fn chat_body(model: &str, messages: &[ChatMessage], g: &GenerationConfig) -> serde_json::Value {
    json!({
        "model": model,
        "messages": messages,
        "stream": true,
        // gemma4 can "think" before answering; that only adds latency here.
        "think": false,
        "keep_alive": -1,
        "options": {
            "temperature": g.temperature,
            "num_predict": g.num_predict,
            "num_ctx": g.num_ctx,
        },
    })
}

fn truncate(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Splits a byte stream into newline-terminated lines, keeping partial lines between
/// chunks. A UTF-8 character split across chunks is fine: lines are decoded only once
/// complete.
#[derive(Debug, Default)]
pub struct LineSplitter {
    buf: Vec<u8>,
}

impl LineSplitter {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, OllamaError> {
        self.buf.extend_from_slice(bytes);
        let mut lines = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if !line.iter().all(u8::is_ascii_whitespace) {
                lines.push(line);
            }
        }
        if self.buf.len() > MAX_LINE {
            return Err(OllamaError::Decode("line too long".into()));
        }
        Ok(lines)
    }

    /// Whatever is left once the stream ends (Ollama ends every line with '\n').
    pub fn finish(self) -> Option<Vec<u8>> {
        (!self.buf.iter().all(u8::is_ascii_whitespace)).then_some(self.buf)
    }
}

fn parse_line(line: &[u8]) -> Result<ChatChunk, OllamaError> {
    let parsed: ChatLine =
        serde_json::from_slice(line).map_err(|e| OllamaError::Decode(e.to_string()))?;
    if let Some(error) = parsed.error {
        return Err(OllamaError::Status {
            status: 200,
            message: truncate(&error, 200),
        });
    }
    if parsed.done {
        return Ok(ChatChunk::Done {
            reason: parsed.done_reason.unwrap_or_default(),
            prompt_tokens: parsed.prompt_eval_count,
            output_tokens: parsed.eval_count,
        });
    }
    Ok(ChatChunk::Delta(
        parsed.message.map(|m| m.content).unwrap_or_default(),
    ))
}

struct DecodeState<S> {
    body: Pin<Box<S>>,
    lines: Option<LineSplitter>,
    pending: VecDeque<Result<ChatChunk, OllamaError>>,
    finished: bool,
}

/// Turn Ollama's NDJSON chat stream into `ChatChunk`s. The stream ends after `Done` or
/// the first error; a body that ends without `done: true` is an error.
pub fn decode_chat_stream<S, B, E>(body: S) -> ChatStream
where
    S: Stream<Item = Result<B, E>> + Send + 'static,
    B: AsRef<[u8]>,
    E: Into<OllamaError>,
{
    let state = DecodeState {
        body: Box::pin(body),
        lines: Some(LineSplitter::default()),
        pending: VecDeque::new(),
        finished: false,
    };
    Box::pin(futures_util::stream::unfold(state, |mut st| async move {
        loop {
            if let Some(item) = st.pending.pop_front() {
                return Some((item, st));
            }
            if st.finished {
                return None;
            }
            match st.body.next().await {
                Some(Ok(bytes)) => {
                    let splitter = st.lines.as_mut()?;
                    match splitter.push(bytes.as_ref()) {
                        Ok(lines) => {
                            for line in lines {
                                let item = parse_line(&line);
                                let stop = !matches!(item, Ok(ChatChunk::Delta(_)));
                                st.pending.push_back(item);
                                if stop {
                                    st.finished = true;
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            st.pending.push_back(Err(e));
                            st.finished = true;
                        }
                    }
                }
                Some(Err(e)) => {
                    st.pending.push_back(Err(e.into()));
                    st.finished = true;
                }
                None => {
                    st.finished = true;
                    let rest = st.lines.take().and_then(LineSplitter::finish);
                    let item = match rest {
                        Some(line) => parse_line(&line).and_then(|chunk| match chunk {
                            done @ ChatChunk::Done { .. } => Ok(done),
                            ChatChunk::Delta(_) => Err(early_end()),
                        }),
                        None => Err(early_end()),
                    };
                    st.pending.push_back(item);
                }
            }
        }
    }))
}

fn early_end() -> OllamaError {
    OllamaError::Decode("stream ended before done".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    fn ndjson(parts: &[&str]) -> ChatStream {
        let chunks: Vec<Result<Vec<u8>, Infallible>> =
            parts.iter().map(|p| Ok(p.as_bytes().to_vec())).collect();
        decode_chat_stream(futures_util::stream::iter(chunks))
    }

    impl From<Infallible> for OllamaError {
        fn from(never: Infallible) -> Self {
            match never {}
        }
    }

    async fn collect(stream: ChatStream) -> Vec<Result<ChatChunk, String>> {
        stream
            .map(|item| item.map_err(|e| e.to_string()))
            .collect()
            .await
    }

    const DONE: &str = r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":28,"eval_count":2}"#;

    #[tokio::test]
    async fn decodes_lines_split_across_chunks() {
        let a = r#"{"message":{"role":"assistant","content":"Nam "},"done":false}"#;
        let b = r#"{"message":{"role":"assistant","content":"café"},"done":false}"#;
        let whole = format!("{a}\n{b}\n{DONE}\n");
        // Split inside a line and inside the two-byte "é".
        let cut = whole.find('é').unwrap() + 1;
        let bytes = whole.as_bytes();
        let chunks: Vec<Result<Vec<u8>, Infallible>> = vec![
            Ok(bytes[..10].to_vec()),
            Ok(bytes[10..cut].to_vec()),
            Ok(bytes[cut..].to_vec()),
        ];
        let items = collect(decode_chat_stream(futures_util::stream::iter(chunks))).await;
        assert_eq!(
            items,
            vec![
                Ok(ChatChunk::Delta("Nam ".into())),
                Ok(ChatChunk::Delta("café".into())),
                Ok(ChatChunk::Done {
                    reason: "stop".into(),
                    prompt_tokens: 28,
                    output_tokens: 2
                }),
            ]
        );
    }

    #[tokio::test]
    async fn stops_at_done_and_ignores_trailing_lines() {
        let items = collect(ndjson(&[&format!("{DONE}\n{{\"bogus\n")])).await;
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0], Ok(ChatChunk::Done { .. })));
    }

    #[tokio::test]
    async fn early_end_and_errors_are_reported() {
        let partial = r#"{"message":{"content":"Nam"},"done":false}"#;
        let items = collect(ndjson(&[&format!("{partial}\n")])).await;
        assert!(
            items
                .last()
                .unwrap()
                .as_ref()
                .unwrap_err()
                .contains("ended before done")
        );

        let items = collect(ndjson(&["{\"error\":\"model crashed\"}\n"])).await;
        assert_eq!(items.len(), 1);
        assert!(items[0].as_ref().unwrap_err().contains("model crashed"));

        let items = collect(ndjson(&["not json\n"])).await;
        assert!(items[0].is_err());
    }

    #[tokio::test]
    async fn refuses_overlong_lines() {
        let long = "x".repeat(MAX_LINE + 1);
        let items = collect(ndjson(&[&long])).await;
        assert!(items[0].as_ref().unwrap_err().contains("too long"));
    }

    #[test]
    fn chat_body_has_no_tools_and_pins_options() {
        let g = GenerationConfig {
            temperature: 0.3,
            num_predict: 400,
            num_ctx: 8192,
        };
        let messages = [ChatMessage {
            role: Role::System,
            content: "s".into(),
        }];
        let body = chat_body("gemma4:12b", &messages, &g);
        // AGENTS.md rule 2: the model gets no tools.
        assert!(body.get("tools").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["stream"], true);
        assert_eq!(body["keep_alive"], -1);
        assert_eq!(body["options"]["num_predict"], 400);
        assert_eq!(body["options"]["num_ctx"], 8192);
    }
}
