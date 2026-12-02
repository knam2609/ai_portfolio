//! API configuration, read from a TOML file at startup.
//!
//! The config holds no secrets (AGENTS.md rule 7). Phase 3 adds paths to secret files,
//! never the secrets themselves. Unknown keys are rejected so a typo can't silently turn
//! a control off.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;

use crate::util::is_lower_hex;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read config {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse config: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid config: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub ollama: OllamaConfig,
    pub generation: GenerationConfig,
    pub retrieval: RetrievalConfig,
    pub sessions: SessionConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Must be a loopback address: only cloudflared reaches the API (AGENTS.md rule 6).
    pub bind: SocketAddr,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OllamaConfig {
    /// `http://127.0.0.1:<port>` or `http://[::1]:<port>`. Host names are refused, because
    /// `localhost` can be pointed elsewhere.
    pub url: String,
    pub chat_model: String,
    /// sha256 digest of the chat model, as `/api/tags` reports it. The API refuses to start
    /// if the installed model differs.
    pub chat_digest: String,
    pub embed_model: String,
    pub embed_digest: String,
    pub embed_timeout_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationConfig {
    pub temperature: f32,
    pub num_predict: u32,
    pub num_ctx: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievalConfig {
    /// Path to `index.json`. A relative path is relative to the config file.
    pub index: PathBuf,
    /// Optional pin. Without it the index is still checked against its `.sha256` file.
    #[serde(default)]
    pub index_sha256: Option<String>,
    pub top_k: usize,
    /// Cosine similarity a chunk needs to count as a match. With no match the API sends a
    /// fixed reply and doesn't call the chat model.
    pub min_score: f32,
    /// Budget for retrieved text in one prompt.
    pub max_context_chars: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionConfig {
    pub ttl_secs: u64,
    /// Question-and-answer pairs kept per session; older ones are dropped.
    pub max_turns: usize,
    pub max_sessions: usize,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let base = path.parent().unwrap_or(Path::new("."));
        Self::from_toml(&text, base)
    }

    /// Parse and validate. Relative paths are resolved against `base_dir`.
    pub fn from_toml(text: &str, base_dir: &Path) -> Result<Self, ConfigError> {
        let mut config: Config = toml::from_str(text)?;
        if config.retrieval.index.is_relative() {
            config.retrieval.index = base_dir.join(&config.retrieval.index);
        }
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let bad = |msg: String| Err(ConfigError::Invalid(msg));

        if !self.server.bind.ip().is_loopback() {
            return bad(format!(
                "server.bind must be a loopback address (AGENTS.md rule 6), got {}",
                self.server.bind
            ));
        }
        loopback_http_url(&self.ollama.url).map_err(ConfigError::Invalid)?;

        let o = &self.ollama;
        for (name, value) in [
            ("chat_model", &o.chat_model),
            ("embed_model", &o.embed_model),
        ] {
            if value.trim().is_empty() {
                return bad(format!("ollama.{name} is empty"));
            }
        }
        for (name, value) in [
            ("chat_digest", &o.chat_digest),
            ("embed_digest", &o.embed_digest),
        ] {
            if !is_lower_hex(value, 64) {
                return bad(format!("ollama.{name} must be 64 lowercase hex characters"));
            }
        }
        if !(1..=300).contains(&o.embed_timeout_secs) {
            return bad("ollama.embed_timeout_secs must be 1..=300".into());
        }

        let g = &self.generation;
        if !(0.0..=2.0).contains(&g.temperature) {
            return bad("generation.temperature must be 0..=2".into());
        }
        if !(1..=2048).contains(&g.num_predict) {
            return bad("generation.num_predict must be 1..=2048".into());
        }
        if !(1024..=32768).contains(&g.num_ctx) {
            return bad("generation.num_ctx must be 1024..=32768".into());
        }

        let r = &self.retrieval;
        if let Some(pin) = &r.index_sha256
            && !is_lower_hex(pin, 64)
        {
            return bad("retrieval.index_sha256 must be 64 lowercase hex characters".into());
        }
        if !(1..=10).contains(&r.top_k) {
            return bad("retrieval.top_k must be 1..=10".into());
        }
        if !(-1.0..=1.0).contains(&r.min_score) {
            return bad("retrieval.min_score must be -1..=1".into());
        }
        if !(1000..=20000).contains(&r.max_context_chars) {
            return bad("retrieval.max_context_chars must be 1000..=20000".into());
        }

        let s = &self.sessions;
        if !(60..=86400).contains(&s.ttl_secs) {
            return bad("sessions.ttl_secs must be 60..=86400".into());
        }
        if !(1..=20).contains(&s.max_turns) {
            return bad("sessions.max_turns must be 1..=20".into());
        }
        if !(1..=100_000).contains(&s.max_sessions) {
            return bad("sessions.max_sessions must be 1..=100000".into());
        }
        Ok(())
    }
}

impl OllamaConfig {
    pub fn embed_timeout(&self) -> Duration {
        Duration::from_secs(self.embed_timeout_secs)
    }
}

impl SessionConfig {
    pub fn ttl(&self) -> Duration {
        Duration::from_secs(self.ttl_secs)
    }
}

/// Parse an Ollama base URL, accepting only plain http to a loopback IP literal
/// (AGENTS.md rule 6). Returns the URL with any trailing slash removed from the path.
pub fn loopback_http_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|e| format!("ollama.url is not a URL: {e}"))?;
    if url.scheme() != "http" {
        return Err("ollama.url must use http (Ollama is on loopback)".into());
    }
    // host_str() gives IPv6 literals in brackets; names like "localhost" don't parse as IPs.
    let host = url.host_str().unwrap_or("");
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if !loopback {
        return Err(format!(
            "ollama.url must be a loopback IP such as 127.0.0.1 (AGENTS.md rule 6), got {raw}"
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("ollama.url must not carry credentials".into());
    }
    if url.query().is_some() || url.fragment().is_some() || url.path() != "/" {
        return Err("ollama.url must not have a path, query or fragment".into());
    }
    Ok(url)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const DIGEST_A: &str =
        "c7597fc90b86aff6965317f37dd5465402284e26382d9b4bf2dfe3ef1491f4b6";
    pub(crate) const DIGEST_B: &str =
        "0a109f422b47e3a30ba2b10eca18548e944e8a23073ee3f3e947efcf3c45e59f";

    pub(crate) fn sample_toml(bind: &str, ollama: &str) -> String {
        format!(
            r#"
[server]
bind = "{bind}"

[ollama]
url = "{ollama}"
chat_model = "gemma4:12b"
chat_digest = "{DIGEST_A}"
embed_model = "nomic-embed-text:latest"
embed_digest = "{DIGEST_B}"
embed_timeout_secs = 30

[generation]
temperature = 0.3
num_predict = 400
num_ctx = 8192

[retrieval]
index = "dist/index.json"
top_k = 4
min_score = 0.57
max_context_chars = 9000

[sessions]
ttl_secs = 1800
max_turns = 6
max_sessions = 10000
"#
        )
    }

    fn parse(text: &str) -> Result<Config, ConfigError> {
        Config::from_toml(text, Path::new("/etc/portfolio"))
    }

    #[test]
    fn accepts_loopback_config_and_resolves_index_path() {
        let config = parse(&sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434")).unwrap();
        assert_eq!(
            config.retrieval.index,
            PathBuf::from("/etc/portfolio/dist/index.json")
        );
        parse(&sample_toml("[::1]:8080", "http://[::1]:11434")).unwrap();
    }

    #[test]
    fn rejects_non_loopback_bind() {
        // AGENTS.md rule 6: the API listens only on 127.0.0.1.
        for bind in ["0.0.0.0:8080", "192.168.1.20:8080", "[::]:8080"] {
            let err = parse(&sample_toml(bind, "http://127.0.0.1:11434")).unwrap_err();
            assert!(err.to_string().contains("loopback"), "{bind}: {err}");
        }
    }

    #[test]
    fn rejects_non_loopback_or_odd_ollama_urls() {
        for url in [
            "http://0.0.0.0:11434",
            "http://10.0.0.5:11434",
            "http://localhost:11434",
            "http://example.com:11434",
            "https://127.0.0.1:11434",
            "http://user:pw@127.0.0.1:11434",
            "http://127.0.0.1:11434/api",
            "http://127.0.0.1:11434/?x=1",
            "not a url",
        ] {
            assert!(
                parse(&sample_toml("127.0.0.1:8080", url)).is_err(),
                "accepted {url}"
            );
        }
    }

    #[test]
    fn rejects_unknown_keys() {
        let text = sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434")
            .replace("[server]\n", "[server]\nallow_remote = true\n");
        assert!(matches!(parse(&text), Err(ConfigError::Parse(_))));
    }

    #[test]
    fn rejects_bad_digests_and_ranges() {
        let base = sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434");
        for (from, to) in [
            (DIGEST_A, "c7597fc90b86"),
            (DIGEST_B, &DIGEST_B.to_uppercase()),
            ("temperature = 0.3", "temperature = 5.0"),
            ("top_k = 4", "top_k = 0"),
            ("max_turns = 6", "max_turns = 0"),
            ("ttl_secs = 1800", "ttl_secs = 5"),
        ] {
            let text = base.replace(from, to);
            assert!(parse(&text).is_err(), "accepted {to}");
        }
    }

    #[test]
    fn shipped_dev_config_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/dev.toml");
        Config::load(&path).unwrap();
    }
}
