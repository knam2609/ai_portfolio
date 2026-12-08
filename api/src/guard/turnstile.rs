//! Cloudflare Turnstile check for `POST /v1/session` (docs/PLAN.md, "Endpoints").
//!
//! The widget on the site gives the browser a one-use token; the API asks Cloudflare's
//! siteverify endpoint whether it is genuine before starting a session. Besides
//! `success`, the reply must name one of our hostnames, and a result produced with one
//! of Cloudflare's test keys is refused unless the config allows them (development only;
//! config validation refuses them for a production config).
//!
//! The secret goes only to the configured siteverify URL: no proxies, no redirects,
//! https in production. The visitor's token is never logged.

use std::net::IpAddr;

use futures_util::StreamExt;
use reqwest::Url;
use serde::{Deserialize, Serialize};

use crate::config::TurnstileConfig;
use crate::secrets::Secret;
use crate::util::install_crypto_provider;

/// Longest token accepted (Cloudflare documents 2048 characters).
pub const MAX_TOKEN_LEN: usize = 2048;
const MAX_REPLY_BYTES: usize = 16 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TurnstileError {
    /// The visitor failed the check. The reason is Cloudflare's error codes or ours,
    /// never the token, so it can be logged.
    #[error("turnstile rejected the token: {0}")]
    Rejected(String),
    /// siteverify couldn't be reached or answered oddly.
    #[error("turnstile siteverify failed: {0}")]
    Unavailable(String),
}

#[derive(Debug)]
pub struct Turnstile {
    http: reqwest::Client,
    url: Url,
    secret: String,
    hostnames: Vec<String>,
    allow_test_keys: bool,
}

#[derive(Serialize)]
struct VerifyRequest<'a> {
    secret: &'a str,
    response: &'a str,
    remoteip: String,
}

#[derive(Debug, Deserialize)]
struct VerifyReply {
    success: bool,
    #[serde(default, rename = "error-codes")]
    error_codes: Vec<String>,
    #[serde(default)]
    hostname: Option<String>,
    #[serde(default)]
    metadata: Option<VerifyMetadata>,
}

#[derive(Debug, Deserialize)]
struct VerifyMetadata {
    #[serde(default)]
    result_with_testing_key: bool,
}

impl Turnstile {
    /// `config` is already validated: the URL is https, or a loopback mock in tests.
    pub fn new(config: &TurnstileConfig, secret: &Secret) -> Result<Self, TurnstileError> {
        install_crypto_provider();
        let url = Url::parse(&config.verify_url)
            .map_err(|e| TurnstileError::Unavailable(format!("bad verify_url: {e}")))?;
        let secret = String::from_utf8(secret.expose().to_vec())
            .map_err(|_| TurnstileError::Unavailable("secret is not text".into()))?;
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(url.scheme() == "https")
            .tls_version_min(reqwest::tls::Version::TLS_1_2)
            .timeout(config.timeout())
            .user_agent("portfolio-api")
            .build()
            .map_err(|e| TurnstileError::Unavailable(e.to_string()))?;
        Ok(Self {
            http,
            url,
            secret,
            hostnames: config.hostnames.clone(),
            allow_test_keys: config.allow_test_keys,
        })
    }

    /// Ask siteverify about `token`, sent by a visitor at `ip`.
    pub async fn verify(&self, token: &str, ip: IpAddr) -> Result<(), TurnstileError> {
        let token = token.trim();
        if token.is_empty()
            || token.len() > MAX_TOKEN_LEN
            || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(TurnstileError::Rejected("malformed token".into()));
        }
        let unavailable =
            |e: reqwest::Error| TurnstileError::Unavailable(e.without_url().to_string());
        let response = self
            .http
            .post(self.url.clone())
            .json(&VerifyRequest {
                secret: &self.secret,
                response: token,
                remoteip: ip.to_string(),
            })
            .send()
            .await
            .map_err(unavailable)?;
        if !response.status().is_success() {
            return Err(TurnstileError::Unavailable(format!(
                "HTTP {}",
                response.status().as_u16()
            )));
        }
        let mut body = Vec::new();
        let mut chunks = response.bytes_stream();
        while let Some(chunk) = chunks.next().await {
            body.extend_from_slice(&chunk.map_err(unavailable)?);
            if body.len() > MAX_REPLY_BYTES {
                return Err(TurnstileError::Unavailable("reply too large".into()));
            }
        }
        let reply: VerifyReply = serde_json::from_slice(&body)
            .map_err(|e| TurnstileError::Unavailable(format!("bad reply: {e}")))?;
        self.judge(&reply)
    }

    fn judge(&self, reply: &VerifyReply) -> Result<(), TurnstileError> {
        if !reply.success {
            let codes = reply
                .error_codes
                .iter()
                .map(|c| safe_code(c))
                .collect::<Vec<_>>()
                .join(",");
            return Err(TurnstileError::Rejected(format!("error codes [{codes}]")));
        }
        let testing = reply
            .metadata
            .as_ref()
            .is_some_and(|m| m.result_with_testing_key);
        if testing {
            return if self.allow_test_keys {
                Ok(())
            } else {
                Err(TurnstileError::Rejected("made with a test key".into()))
            };
        }
        match reply.hostname.as_deref() {
            Some(host) if self.hostnames.iter().any(|h| h == host) => Ok(()),
            _ => Err(TurnstileError::Rejected("hostname not allowed".into())),
        }
    }
}

/// Cloudflare's error codes are short slugs; anything else is not echoed into logs.
fn safe_code(code: &str) -> &str {
    let ok = code.len() <= 40
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok { code } else { "?" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn turnstile(allow_test_keys: bool) -> Turnstile {
        let config = TurnstileConfig {
            secret_file: "/unused".into(),
            verify_url: "http://127.0.0.1:9/siteverify".into(),
            hostnames: vec!["yourname.dev".into()],
            allow_test_keys,
            timeout_secs: 1,
        };
        Turnstile::new(&config, &Secret::new(b"0x4AAAAAAA-test-secret".to_vec())).unwrap()
    }

    fn reply(value: serde_json::Value) -> VerifyReply {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn accepts_a_real_pass_for_our_hostname_only() {
        let t = turnstile(false);
        t.judge(&reply(json!({"success": true, "hostname": "yourname.dev"})))
            .unwrap();
        for bad in [
            json!({"success": true, "hostname": "evil.example"}),
            json!({"success": true}),
            json!({"success": false, "hostname": "yourname.dev",
                   "error-codes": ["timeout-or-duplicate"]}),
        ] {
            assert!(
                matches!(
                    t.judge(&reply(bad.clone())),
                    Err(TurnstileError::Rejected(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn test_key_results_need_allow_test_keys() {
        // What siteverify really returns for Cloudflare's always-pass test secret.
        let test = json!({"success": true, "hostname": "example.com",
                          "metadata": {"result_with_testing_key": true}});
        let err = turnstile(false).judge(&reply(test.clone())).unwrap_err();
        assert!(err.to_string().contains("test key"));
        turnstile(true).judge(&reply(test)).unwrap();
    }

    #[test]
    fn error_codes_are_logged_only_if_they_look_like_codes() {
        let err = turnstile(false)
            .judge(&reply(json!({"success": false,
                "error-codes": ["invalid-input-response", "<script>alert(1)</script>"]})))
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "turnstile rejected the token: error codes [invalid-input-response,?]"
        );
    }

    #[tokio::test]
    async fn malformed_tokens_are_refused_without_a_request() {
        let t = turnstile(true);
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        for token in [
            "",
            "   ",
            "has space",
            "tab\there",
            &"x".repeat(MAX_TOKEN_LEN + 1),
        ] {
            assert!(matches!(
                t.verify(token, ip).await,
                Err(TurnstileError::Rejected(_))
            ));
        }
    }
}
