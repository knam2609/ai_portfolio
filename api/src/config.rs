//! API configuration, read from a TOML file at startup.
//!
//! The config holds no secrets (AGENTS.md rule 7), only paths to secret files. Unknown keys
//! are rejected so a typo can't silently turn a control off.
//!
//! A config is a *production* config when any allowed origin is not local (such as
//! `https://yourname.dev`). Production configs can't accept Turnstile test keys, must
//! name a denylist, and must verify Turnstile over https, so a development shortcut can't
//! reach the live site by accident.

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
    pub turnstile: TurnstileConfig,
    pub limits: LimitsConfig,
    pub guard: GuardConfig,
    pub audit: AuditConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Must be a loopback address: only cloudflared reaches the API (AGENTS.md rule 6).
    pub bind: SocketAddr,
    /// Browser origins allowed to call the API (CORS): `https://` origins, or
    /// `http://localhost` and loopback IPs for development. Normalised when loaded.
    pub allowed_origins: Vec<String>,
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
    /// Questions one session may ask in total; after that the visitor starts a new one.
    pub max_messages: u32,
}

pub const DEFAULT_TURNSTILE_URL: &str = "https://challenges.cloudflare.com/turnstile/v0/siteverify";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnstileConfig {
    /// File holding the Turnstile secret key, mode 0600. Relative to the config file.
    pub secret_file: PathBuf,
    /// Cloudflare's siteverify endpoint. Only tests point it elsewhere (a loopback mock).
    #[serde(default = "default_turnstile_url")]
    pub verify_url: String,
    /// Hostnames the widget may run on, as siteverify reports them.
    pub hostnames: Vec<String>,
    /// Accept Cloudflare's test keys (they pass every check). Development only.
    #[serde(default)]
    pub allow_test_keys: bool,
    pub timeout_secs: u64,
}

fn default_turnstile_url() -> String {
    DEFAULT_TURNSTILE_URL.to_owned()
}

/// Abuse limits (docs/PLAN.md, "Limits"). Rate limits are per client IP, using a bucket
/// that holds `burst` requests and refills one every `refill_secs`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsConfig {
    pub session_burst: u32,
    pub session_refill_secs: u64,
    pub chat_burst: u32,
    pub chat_refill_secs: u64,
    /// Answers generated at once, and how many more may wait. Beyond that: 503.
    pub max_concurrent: usize,
    pub max_queued: usize,
    /// Time allowed to start answering (headers sent), including the wait in the queue.
    pub request_timeout_secs: u64,
    /// Time allowed for a whole streamed answer.
    pub stream_timeout_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuardConfig {
    /// The private denylist shared with kb_lint (gitignored `private_terms.txt`). Required
    /// in production. Relative to the config file.
    #[serde(default)]
    pub denylist_file: Option<PathBuf>,
    /// Exact strings the output guard lets through even though they look like an email
    /// address or phone number. Empty unless Nam publishes a contact on purpose.
    #[serde(default)]
    pub allowed: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditConfig {
    /// SQLite file for redacted transcripts. Relative to the config file.
    pub db: PathBuf,
    /// File holding the key for hashing IP addresses (64+ hex characters, mode 0600).
    pub ip_key_file: PathBuf,
    /// Rows older than this are deleted. At most 30, as the privacy page promises.
    pub retention_days: u32,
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
        for path in [
            &mut config.retrieval.index,
            &mut config.turnstile.secret_file,
            &mut config.audit.db,
            &mut config.audit.ip_key_file,
        ] {
            resolve(path, base_dir);
        }
        if let Some(path) = &mut config.guard.denylist_file {
            resolve(path, base_dir);
        }
        config.server.allowed_origins = config
            .server
            .allowed_origins
            .iter()
            .map(|o| parse_origin(o))
            .collect::<Result<_, _>>()
            .map_err(ConfigError::Invalid)?;
        config.validate()?;
        Ok(config)
    }

    /// True when any allowed origin is a real site rather than a local dev server.
    pub fn is_production(&self) -> bool {
        self.server
            .allowed_origins
            .iter()
            .any(|o| !is_local_origin(o))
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
        if !(1..=100).contains(&s.max_messages) {
            return bad("sessions.max_messages must be 1..=100".into());
        }

        if !(1..=10).contains(&self.server.allowed_origins.len()) {
            return bad("server.allowed_origins must list 1 to 10 origins".into());
        }

        let t = &self.turnstile;
        let verify = Url::parse(&t.verify_url)
            .map_err(|e| ConfigError::Invalid(format!("turnstile.verify_url: {e}")))?;
        let loopback_mock =
            verify.scheme() == "http" && loopback_http_url(&origin_of(&verify)).is_ok();
        if verify.scheme() != "https" && !loopback_mock {
            return bad("turnstile.verify_url must use https".into());
        }
        if t.hostnames.is_empty()
            || t.hostnames.iter().any(|h| {
                h.is_empty()
                    || !h
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b))
            })
        {
            return bad("turnstile.hostnames must be lowercase host names".into());
        }
        if !(1..=30).contains(&t.timeout_secs) {
            return bad("turnstile.timeout_secs must be 1..=30".into());
        }

        let l = &self.limits;
        for (name, value) in [
            ("session_burst", l.session_burst),
            ("chat_burst", l.chat_burst),
        ] {
            if !(1..=100).contains(&value) {
                return bad(format!("limits.{name} must be 1..=100"));
            }
        }
        for (name, value) in [
            ("session_refill_secs", l.session_refill_secs),
            ("chat_refill_secs", l.chat_refill_secs),
        ] {
            if !(1..=3600).contains(&value) {
                return bad(format!("limits.{name} must be 1..=3600"));
            }
        }
        if !(1..=16).contains(&l.max_concurrent) {
            return bad("limits.max_concurrent must be 1..=16".into());
        }
        if l.max_queued > 64 {
            return bad("limits.max_queued must be 0..=64".into());
        }
        if !(1..=300).contains(&l.request_timeout_secs) {
            return bad("limits.request_timeout_secs must be 1..=300".into());
        }
        if !(1..=600).contains(&l.stream_timeout_secs) {
            return bad("limits.stream_timeout_secs must be 1..=600".into());
        }

        if self
            .guard
            .allowed
            .iter()
            .any(|a| a.trim().is_empty() || a.len() > 200)
        {
            return bad("guard.allowed entries must be 1 to 200 characters".into());
        }

        // The privacy page promises transcripts are deleted after 30 days.
        if !(1..=30).contains(&self.audit.retention_days) {
            return bad("audit.retention_days must be 1..=30".into());
        }

        if self.is_production() {
            if t.allow_test_keys {
                return bad(
                    "turnstile.allow_test_keys is for development; this config allows a \
                     non-local origin"
                        .into(),
                );
            }
            if loopback_mock {
                return bad("turnstile.verify_url must use https in production".into());
            }
            if self.guard.denylist_file.is_none() {
                return bad("guard.denylist_file is required in production".into());
            }
        }
        Ok(())
    }
}

fn resolve(path: &mut PathBuf, base_dir: &Path) {
    if path.is_relative() {
        *path = base_dir.join(&*path);
    }
}

fn origin_of(url: &Url) -> String {
    url.origin().ascii_serialization()
}

fn is_local_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_local_origin(origin: &str) -> bool {
    Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(is_local_host))
        .unwrap_or(false)
}

/// Parse a CORS origin: `https://host[:port]`, or `http://` to localhost or a loopback IP.
/// No wildcards, paths, queries or credentials. Returns the normalised origin.
pub fn parse_origin(raw: &str) -> Result<String, String> {
    let url = Url::parse(raw).map_err(|e| format!("allowed origin {raw:?}: {e}"))?;
    let host = url.host_str().unwrap_or("");
    let scheme_ok = match url.scheme() {
        "https" => !host.is_empty() && !host.contains('*'),
        "http" => is_local_host(host),
        _ => false,
    };
    if !scheme_ok {
        return Err(format!(
            "allowed origin {raw:?} must be https (http only for localhost)"
        ));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(format!(
            "allowed origin {raw:?} must be scheme://host[:port] only"
        ));
    }
    Ok(origin_of(&url))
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

impl TurnstileConfig {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_secs)
    }
}

impl LimitsConfig {
    pub fn request_timeout(&self) -> Duration {
        Duration::from_secs(self.request_timeout_secs)
    }

    pub fn stream_timeout(&self) -> Duration {
        Duration::from_secs(self.stream_timeout_secs)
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
allowed_origins = ["http://localhost:4321"]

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
max_messages = 20

[turnstile]
secret_file = "secrets/turnstile_secret"
hostnames = ["localhost"]
allow_test_keys = true
timeout_secs = 10

[limits]
session_burst = 5
session_refill_secs = 60
chat_burst = 10
chat_refill_secs = 6
max_concurrent = 2
max_queued = 8
request_timeout_secs = 60
stream_timeout_secs = 90

[guard]

[audit]
db = "data/audit.sqlite"
ip_key_file = "secrets/ip_hash_key"
retention_days = 30
"#
        )
    }

    /// The sample config as it would be in production.
    fn production_toml() -> String {
        sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434")
            .replace(
                r#"allowed_origins = ["http://localhost:4321"]"#,
                r#"allowed_origins = ["https://yourname.dev"]"#,
            )
            .replace("allow_test_keys = true", "allow_test_keys = false")
            .replace(
                "[guard]\n",
                "[guard]\ndenylist_file = \"private_terms.txt\"\n",
            )
    }

    fn parse(text: &str) -> Result<Config, ConfigError> {
        Config::from_toml(text, Path::new("/etc/portfolio"))
    }

    #[test]
    fn accepts_loopback_config_and_resolves_paths() {
        let config = parse(&sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434")).unwrap();
        assert_eq!(
            config.retrieval.index,
            PathBuf::from("/etc/portfolio/dist/index.json")
        );
        assert_eq!(
            config.turnstile.secret_file,
            PathBuf::from("/etc/portfolio/secrets/turnstile_secret")
        );
        assert_eq!(
            config.audit.db,
            PathBuf::from("/etc/portfolio/data/audit.sqlite")
        );
        assert_eq!(config.turnstile.verify_url, DEFAULT_TURNSTILE_URL);
        assert!(!config.is_production());
        parse(&sample_toml("[::1]:8080", "http://[::1]:11434")).unwrap();

        let prod = parse(&production_toml()).unwrap();
        assert!(prod.is_production());
        assert_eq!(
            prod.guard.denylist_file,
            Some(PathBuf::from("/etc/portfolio/private_terms.txt"))
        );
    }

    #[test]
    fn origins_are_exact_and_https_except_for_localhost() {
        for ok in [
            "https://yourname.dev",
            "https://yourname.dev/",
            "https://www.yourname.dev:8443",
            "http://localhost:4321",
            "http://127.0.0.1:4321",
            "http://[::1]:4321",
        ] {
            parse_origin(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        assert_eq!(
            parse_origin("https://YourName.dev/").unwrap(),
            "https://yourname.dev"
        );
        for bad in [
            "*",
            "null",
            "http://yourname.dev",
            "http://192.168.1.5:4321",
            "https://*.yourname.dev",
            "https://yourname.dev/path",
            "https://yourname.dev?x=1",
            "https://user@yourname.dev",
            "ftp://yourname.dev",
            "yourname.dev",
        ] {
            assert!(parse_origin(bad).is_err(), "accepted {bad}");
        }
        let text = sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434")
            .replace("http://localhost:4321", "*");
        assert!(parse(&text).is_err());
        let text = sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434").replace(
            r#"allowed_origins = ["http://localhost:4321"]"#,
            "allowed_origins = []",
        );
        assert!(parse(&text).is_err());
    }

    #[test]
    fn production_configs_cannot_use_development_shortcuts() {
        let prod = production_toml();
        for (from, to, why) in [
            (
                "allow_test_keys = false",
                "allow_test_keys = true",
                "test keys",
            ),
            ("denylist_file = \"private_terms.txt\"\n", "", "no denylist"),
            (
                "timeout_secs = 10",
                "timeout_secs = 10\nverify_url = \"http://127.0.0.1:9/siteverify\"",
                "plain-http siteverify",
            ),
        ] {
            assert!(prod.contains(from), "{why}");
            let err = parse(&prod.replace(from, to)).unwrap_err();
            assert!(matches!(err, ConfigError::Invalid(_)), "{why}: {err}");
        }
        // Even in development, siteverify is https or a loopback mock, nothing else.
        let dev = sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434").replace(
            "timeout_secs = 10",
            "timeout_secs = 10\nverify_url = \"http://example.com/siteverify\"",
        );
        assert!(parse(&dev).is_err());
    }

    #[test]
    fn retention_is_at_most_30_days() {
        // The privacy page promises transcripts are deleted after 30 days.
        let base = sample_toml("127.0.0.1:8080", "http://127.0.0.1:11434");
        for days in ["0", "31", "365"] {
            let text = base.replace("retention_days = 30", &format!("retention_days = {days}"));
            assert!(parse(&text).is_err(), "accepted {days}");
        }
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
            ("max_messages = 20", "max_messages = 0"),
            ("chat_burst = 10", "chat_burst = 0"),
            ("max_concurrent = 2", "max_concurrent = 0"),
            ("max_queued = 8", "max_queued = 1000"),
            ("stream_timeout_secs = 90", "stream_timeout_secs = 0"),
            (r#"hostnames = ["localhost"]"#, "hostnames = []"),
            (
                r#"hostnames = ["localhost"]"#,
                r#"hostnames = ["Yourname.dev"]"#,
            ),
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

    /// config/prod.toml.in as `infra/macos/install.sh config` renders it.
    fn shipped_prod_toml() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/prod.toml.in");
        std::fs::read_to_string(path)
            .unwrap()
            .replace("@DOMAIN@", "example.dev")
    }

    #[test]
    fn shipped_prod_template_is_a_strict_production_config() {
        let text = shipped_prod_toml();
        assert!(!text.contains('@'), "an @PLACEHOLDER@ was left unrendered");
        let config = parse(&text).unwrap();
        assert!(config.is_production());
        assert_eq!(config.server.allowed_origins, ["https://example.dev"]);
        assert_eq!(config.turnstile.hostnames, ["example.dev"]);
        assert!(!config.turnstile.allow_test_keys);
        assert!(config.guard.denylist_file.is_some());
        assert!(config.server.bind.ip().is_loopback());
        // Every path is absolute: the daemon's working directory must not matter.
        for path in [
            &config.retrieval.index,
            &config.turnstile.secret_file,
            &config.audit.db,
            &config.audit.ip_key_file,
            config.guard.denylist_file.as_ref().unwrap(),
        ] {
            assert!(
                text.contains(&format!("\"{}\"", path.display())),
                "{path:?} is relative"
            );
        }
    }

    /// Production may differ from development only in where things are, never in the
    /// pinned models or the limits: a change to one file must be made in both.
    #[test]
    fn shipped_prod_template_matches_dev_where_it_should() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dev: toml::Table =
            toml::from_str(&std::fs::read_to_string(dir.join("config/dev.toml")).unwrap()).unwrap();
        let prod: toml::Table = toml::from_str(&shipped_prod_toml()).unwrap();
        for table in ["generation", "sessions", "limits"] {
            assert_eq!(dev[table], prod[table], "[{table}] differs");
        }
        let same = [
            ("ollama", "chat_model"),
            ("ollama", "chat_digest"),
            ("ollama", "embed_model"),
            ("ollama", "embed_digest"),
            ("ollama", "embed_timeout_secs"),
            ("retrieval", "top_k"),
            ("retrieval", "min_score"),
            ("retrieval", "max_context_chars"),
            ("server", "bind"),
            ("turnstile", "timeout_secs"),
            ("audit", "retention_days"),
        ];
        for (table, key) in same {
            assert_eq!(dev[table][key], prod[table][key], "{table}.{key} differs");
        }
        // The service's Ollama is its own instance, not the development one.
        assert_ne!(dev["ollama"]["url"], prod["ollama"]["url"]);
    }
}
