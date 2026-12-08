//! Personal-data patterns, ported from minime_llm's scrubber
//! (`minime_llm/src/minime/data/scrub.py:22-103`).
//!
//! Used twice: the audit log redacts questions and answers with them before writing
//! (AGENTS.md rule 8), and the output guard refuses an answer that contains an email
//! address or a phone-like number.
//!
//! The patterns are deliberately conservative, as in the original: an eager phone
//! pattern eats dates, years and metrics. Tests check both directions.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("built-in pattern compiles")
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| re(r"[\w.+-]+@[\w-]+\.[\w.-]*\w"));
/// "name [at] example [dot] com" and similar.
static OBFUSCATED_EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[\w.+-]+\s*[\[({]\s*at\s*[\])}]\s*[\w-]+\s*[\[({]\s*dot\s*[\])}]\s*[a-z]{2,}")
});
static URL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:https?://|www\.)\S+"));
/// `@handle` after whitespace or at the start (an email's `@` is handled first). The
/// original uses a lookbehind, which Rust's regex lacks, so the boundary is captured.
static HANDLE: LazyLock<Regex> = LazyLock::new(|| re(r"(^|[^\w@.])@[A-Za-z0-9_.]{2,30}"));
static PHONES: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        re(r"\+\d[\d\s().-]{7,}\d"),                     // +61 412 345 678
        re(r"\b0\d{1,3}[\s.-]?\d{3,4}[\s.-]?\d{3,4}\b"), // 0412 345 678, (03) style
        re(r"\b\d{3}[-.]\d{3}[-.]\d{4}\b"),              // 415-555-0134
    ]
});
/// Card, account and ID numbers. Off by default in the original (it eats numbers in
/// code); here the text is chat, so it is on.
static LONG_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d{9,}\b"));
static IPV4: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b"));

/// Replace personal data with placeholders such as `<EMAIL>`. The text is NFKC-normalised
/// first, so full-width digits and similar can't slip past.
pub fn redact(text: &str) -> String {
    let text: String = text.nfkc().collect();
    let text = EMAIL.replace_all(&text, "<EMAIL>");
    let text = OBFUSCATED_EMAIL.replace_all(&text, "<EMAIL>");
    let text = URL.replace_all(&text, "<URL>");
    let text = HANDLE.replace_all(&text, "${1}<HANDLE>");
    let text = IPV4.replace_all(&text, "<IP>");
    let mut text = text.into_owned();
    for phone in PHONES.iter() {
        text = phone.replace_all(&text, "<PHONE>").into_owned();
    }
    LONG_NUMBER.replace_all(&text, "<NUMBER>").into_owned()
}

/// True if NFKC-normalised `text` contains an email address, plain or obfuscated.
pub fn has_email(text: &str) -> bool {
    EMAIL.is_match(text) || OBFUSCATED_EMAIL.is_match(text)
}

/// True if NFKC-normalised `text` contains a phone-like or other long number.
pub fn has_phone(text: &str) -> bool {
    PHONES.iter().any(|p| p.is_match(text)) || LONG_NUMBER.is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_contact_details() {
        for (raw, want) in [
            (
                "mail me at jo.smith+cv@example.com.au",
                "mail me at <EMAIL>",
            ),
            ("jo [at] example [dot] com", "<EMAIL>"),
            ("see https://evil.example/x?y=1 now", "see <URL> now"),
            ("or www.example.com", "or <URL>"),
            ("ping @recruiter_jo please", "ping <HANDLE> please"),
            ("@start_of_line hi", "<HANDLE> hi"),
            ("call +61 412 345 678", "call <PHONE>"),
            ("call 0412 345 678", "call <PHONE>"),
            ("call 0412-345-678", "call <PHONE>"),
            ("call 415-555-0134", "call <PHONE>"),
            ("card 4111111111111111", "card <NUMBER>"),
            ("from 203.0.113.7 today", "from <IP> today"),
            ("full-width ０４１２ ３４５ ６７８", "full-width <PHONE>"),
        ] {
            assert_eq!(redact(raw), want, "{raw}");
        }
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "Nam studied 2019-2022 and 2023-2025.",
            "GridCast forecasts 5-minute demand; MAPE 0.0345 on 63,378,240 rows.",
            "Version 1.2.3, Python 3.12, 24 GB RAM, top-4 retrieval.",
            "Score 0.912 at epoch 12; batch 512.",
            "Ask about edge_royale or VN-Index.",
            "Write to the team@ channel? No: @ alone isn't a handle.",
        ] {
            assert_eq!(redact(text), text);
            assert!(!has_email(text) && !has_phone(text), "{text}");
        }
    }

    #[test]
    fn detectors_match_the_redactor() {
        assert!(has_email("a.b@example.org"));
        assert!(has_email("jo (at) example (dot) com"));
        assert!(has_phone("+61 412 345 678"));
        assert!(has_phone("call 0412345678"));
        assert!(has_phone("ID 123456789"));
        assert!(!has_phone("12345678"));
    }
}
