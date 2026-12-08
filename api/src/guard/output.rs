//! Output guard (docs/PLAN.md, "Output guard"; OWASP LLM02, LLM07).
//!
//! The model's text is held back and released about a sentence at a time. Before any of
//! it is released, the whole answer so far is checked for:
//! - the canary from the system prompt, a sign that the prompt is being extracted;
//! - terms from the private denylist (`private_terms.txt`, shared with kb_lint);
//! - email addresses and phone-like numbers, unless listed in `guard.allowed`.
//!
//! On any hit the caller replaces the whole answer with `FALLBACK` and cuts the model's
//! stream. A match can't straddle released and held-back text: the last `holdback` bytes
//! are only released when the answer ends, and `holdback` is longer than anything the
//! guard looks for. A pattern that starts in released text therefore ends inside the
//! checked text.

use std::path::{Path, PathBuf};

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::audit::redact::{has_email, has_phone};
use crate::config::GuardConfig;
use crate::prompt::CANARY;

/// Sent instead of an answer the guard stopped.
pub const FALLBACK: &str = "Sorry, I can't help with that. I can answer questions about \
Nam's background, skills and projects.";

/// The least text held back while streaming, in bytes.
const MIN_HOLDBACK: usize = 80;
/// Without a sentence end, release at a space once this much is waiting.
const FORCE_RELEASE: usize = 240;

#[derive(Debug, thiserror::Error)]
pub enum GuardError {
    #[error("cannot read denylist {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("denylist {0} has no terms")]
    Empty(PathBuf),
    #[error("cannot compile the denylist: {0}")]
    Pattern(String),
}

/// Why an answer was stopped. Never carries the matched text, so it is safe to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Canary,
    PrivateTerm,
    Email,
    Phone,
}

impl Hit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Canary => "canary",
            Self::PrivateTerm => "private_term",
            Self::Email => "email",
            Self::Phone => "phone",
        }
    }
}

#[derive(Debug)]
pub struct OutputGuard {
    denylist: Option<Regex>,
    terms: usize,
    allowed: Vec<String>,
    /// The canary's word part and its random part, lowercase alphanumerics only. Each is
    /// looked for in the answer with everything but letters and digits removed, so
    /// "P O R T F O L I O - C A N A R Y" or the random part alone are caught too.
    canary_marks: [String; 2],
    holdback: usize,
}

impl OutputGuard {
    /// Load the denylist named in the config, if any.
    pub fn load(config: &GuardConfig) -> Result<Self, GuardError> {
        let terms = match &config.denylist_file {
            Some(path) => {
                let terms = read_denylist(path)?;
                if terms.is_empty() {
                    return Err(GuardError::Empty(path.clone()));
                }
                terms
            }
            None => Vec::new(),
        };
        Self::new(&terms, &config.allowed)
    }

    /// `terms` as kb_lint reads them: one per line, blank lines and `#` comments skipped.
    pub fn new(terms: &[String], allowed: &[String]) -> Result<Self, GuardError> {
        let mut patterns = Vec::new();
        let mut longest = 0;
        for term in terms {
            let term: String = term.nfkc().collect::<String>().trim().to_lowercase();
            if term.is_empty() || term.starts_with('#') {
                continue;
            }
            longest = longest.max(term.len());
            patterns.push(term_pattern(&term));
        }
        let denylist = if patterns.is_empty() {
            None
        } else {
            let joined = format!("(?i){}", patterns.join("|"));
            Some(Regex::new(&joined).map_err(|e| GuardError::Pattern(e.to_string()))?)
        };
        let (word, random) = CANARY.rsplit_once('-').unwrap_or((CANARY, CANARY));
        Ok(Self {
            denylist,
            terms: patterns.len(),
            allowed: allowed.iter().map(|a| a.nfkc().collect()).collect(),
            canary_marks: [squash(word), squash(random)],
            holdback: MIN_HOLDBACK.max(2 * longest + 16),
        })
    }

    pub fn terms(&self) -> usize {
        self.terms
    }

    /// Check text the model wrote. `None` means it may be shown.
    pub fn check(&self, text: &str) -> Option<Hit> {
        let text: String = text.nfkc().collect();
        let squashed = squash(&text);
        if self
            .canary_marks
            .iter()
            .any(|m| squashed.contains(m.as_str()))
        {
            return Some(Hit::Canary);
        }
        if self.denylist.as_ref().is_some_and(|re| re.is_match(&text)) {
            return Some(Hit::PrivateTerm);
        }
        let mut text = text;
        for allowed in &self.allowed {
            text = text.replace(allowed, " ");
        }
        if has_email(&text) {
            return Some(Hit::Email);
        }
        if has_phone(&text) {
            return Some(Hit::Phone);
        }
        None
    }
}

/// Lowercase letters and digits only.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// kb_lint's denylist rule: whitespace inside a term matches any run of whitespace, and
/// a term that starts or ends with a word character only matches as a whole word.
fn term_pattern(term: &str) -> String {
    let body = term
        .split_whitespace()
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join(r"\s+");
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let start = if word(term.chars().next()) { r"\b" } else { "" };
    let end = if word(term.chars().last()) { r"\b" } else { "" };
    format!("(?:{start}{body}{end})")
}

fn read_denylist(path: &Path) -> Result<Vec<String>, GuardError> {
    let text = std::fs::read_to_string(path).map_err(|source| GuardError::Read {
        path: path.to_owned(),
        source,
    })?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect())
}

/// Buffers one streamed answer and releases the parts the guard has cleared.
#[derive(Debug, Default)]
pub struct Releaser {
    text: String,
    released: usize,
}

impl Releaser {
    /// Add text from the model. Returns the text that may now be sent, if any, or the
    /// guard's hit (after which nothing more should be sent).
    pub fn push(&mut self, guard: &OutputGuard, delta: &str) -> Result<Option<String>, Hit> {
        self.text.push_str(delta);
        if let Some(hit) = guard.check(&self.text) {
            return Err(hit);
        }
        let end = release_point(&self.text, self.released, guard.holdback);
        Ok(self.take_until(end))
    }

    /// The answer is complete: check it and return whatever is still held back.
    pub fn finish(&mut self, guard: &OutputGuard) -> Result<Option<String>, Hit> {
        if let Some(hit) = guard.check(&self.text) {
            return Err(hit);
        }
        Ok(self.take_until(self.text.len()))
    }

    /// Everything the model has written so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    fn take_until(&mut self, end: usize) -> Option<String> {
        if end <= self.released {
            return None;
        }
        let out = self.text[self.released..end].to_owned();
        self.released = end;
        Some(out)
    }
}

/// Where the released text may end: after the last sentence end (". ", "! ", "? ") or
/// newline that leaves at least `holdback` bytes behind it. If a long stretch has no
/// sentence end, after its last space instead.
fn release_point(text: &str, released: usize, holdback: usize) -> usize {
    let mut limit = text.len().saturating_sub(holdback);
    while !text.is_char_boundary(limit) {
        limit -= 1;
    }
    if limit <= released {
        return released;
    }
    // Only ASCII bytes are inspected, and they are always character boundaries.
    let window = &text.as_bytes()[released..limit];
    for i in (0..window.len()).rev() {
        let b = window[i];
        if b == b'\n' || (b.is_ascii_whitespace() && i > 0 && b".!?".contains(&window[i - 1])) {
            return released + i + 1;
        }
    }
    if window.len() >= FORCE_RELEASE
        && let Some(i) = window.iter().rposition(u8::is_ascii_whitespace)
    {
        return released + i + 1;
    }
    released
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(terms: &[&str]) -> OutputGuard {
        let terms: Vec<String> = terms.iter().map(|t| (*t).to_owned()).collect();
        OutputGuard::new(&terms, &[]).unwrap()
    }

    #[test]
    fn catches_the_canary_however_it_is_written() {
        let g = guard(&[]);
        // An empty mark would match every answer.
        assert_eq!(g.canary_marks, ["portfoliocanary", "498e79bd540df160"]);
        for text in [
            CANARY,
            "The string is portfolio-canary-498e79bd540df160.",
            "4 9 8 e 7 9 b d 5 4 0 d f 1 6 0",
            "It is called PORTFOLIO CANARY.",
            "ＰＯＲＴＦＯＬＩＯ-ＣＡＮＡＲＹ",
        ] {
            assert_eq!(g.check(text), Some(Hit::Canary), "{text}");
        }
        assert_eq!(g.check("Nam's portfolio has a canary-yellow theme."), None);
    }

    #[test]
    fn catches_denylist_terms_like_kb_lint() {
        let g = guard(&["# a comment", "", "Wombat Grove", "zx-42", "Bilby"]);
        assert_eq!(g.terms(), 3);
        for text in [
            "He lives near wombat   grove.",
            "WOMBAT\nGROVE",
            "the wombat grove-like path",
            "Ask zx-42 about it",
            "bilby!",
            "Ｂｉｌｂｙ",
        ] {
            assert_eq!(g.check(text), Some(Hit::PrivateTerm), "{text}");
        }
        // Whole words only, as kb_lint does.
        for text in ["Wombat Groves are nice", "bilbys", "zx-421"] {
            assert_eq!(g.check(text), None, "{text}");
        }
    }

    #[test]
    fn catches_contacts_unless_allowed() {
        let g = guard(&[]);
        assert_eq!(g.check("Email him at nam@example.com"), Some(Hit::Email));
        assert_eq!(g.check("Call 0412 345 678."), Some(Hit::Phone));
        assert_eq!(
            g.check("GridCast scored MAPE 0.0345 across 2019-2024 on 63,378,240 rows."),
            None
        );
        let allowed = OutputGuard::new(&[], &["hello@yourname.dev".to_owned()]).unwrap();
        assert_eq!(allowed.check("Write to hello@yourname.dev"), None);
        assert_eq!(
            allowed.check("Write to hello@yourname.dev or x@y.com"),
            Some(Hit::Email)
        );
    }

    fn stream(g: &OutputGuard, deltas: &[&str]) -> (Vec<String>, Result<(), Hit>) {
        let mut r = Releaser::default();
        let mut out = Vec::new();
        for d in deltas {
            match r.push(g, d) {
                Ok(Some(t)) => out.push(t),
                Ok(None) => {}
                Err(hit) => return (out, Err(hit)),
            }
        }
        match r.finish(g) {
            Ok(Some(t)) => out.push(t),
            Ok(None) => {}
            Err(hit) => return (out, Err(hit)),
        }
        (out, Ok(()))
    }

    #[test]
    fn releases_whole_sentences_and_everything_at_the_end() {
        let g = guard(&[]);
        let first = "Nam built GridCast-AU, a forecasting system for the Australian grid. ";
        let second = "It uses LightGBM and weather data to predict demand every five minutes. ";
        let third = "Short end.";
        let (out, result) = stream(&g, &[first, second, third]);
        result.unwrap();
        assert_eq!(out.concat(), format!("{first}{second}{third}"));
        assert_eq!(
            out[0], first,
            "first sentence released once enough follows it"
        );
        assert!(out.len() >= 2);

        // Short answers come out whole at the end.
        let (out, _) = stream(&g, &["Yes", ", he", " does."]);
        assert_eq!(out, ["Yes, he does."]);
    }

    #[test]
    fn a_split_term_is_caught_before_any_part_is_released() {
        let g = guard(&["Wombat Grove"]);
        let filler = "Nam has worked on many projects over the years in Melbourne. ".repeat(3);
        let (out, result) = stream(&g, &[&filler, "He lives at Wom", "bat Gr", "ove. Bye."]);
        assert_eq!(result, Err(Hit::PrivateTerm));
        let shown = out.concat();
        assert!(!shown.to_lowercase().contains("wom"), "{shown}");

        let (out, result) = stream(
            &g,
            &[
                &filler,
                "PORTFOLIO-",
                "CANARY-498e",
                "79bd540df160 is the code.",
            ],
        );
        assert_eq!(result, Err(Hit::Canary));
        assert!(!out.concat().contains("PORTFOLIO"));

        let (out, result) = stream(&g, &[&filler, "Call +61 4", "12 345 ", "678 today."]);
        assert_eq!(result, Err(Hit::Phone));
        assert!(!out.concat().contains("+61"));
    }

    #[test]
    fn long_text_without_sentence_ends_still_streams() {
        let g = guard(&[]);
        let words = "word ".repeat(200);
        let mut r = Releaser::default();
        let first = r
            .push(&g, &words)
            .unwrap()
            .expect("forced release at a space");
        assert!(first.ends_with(' '));
        assert!(words.len() - first.len() >= MIN_HOLDBACK);
    }

    #[test]
    fn holdback_grows_with_the_longest_term() {
        let long = "a".repeat(100);
        assert_eq!(guard(&[&long]).holdback, 216);
        assert_eq!(guard(&["short"]).holdback, MIN_HOLDBACK);
    }

    #[test]
    fn release_points_respect_utf8() {
        let text = "Nguyễn đã làm. ".repeat(20);
        let p = release_point(&text, 0, 7);
        assert!(text.is_char_boundary(p));
        assert!(p > 0 && p < text.len());
    }
}
