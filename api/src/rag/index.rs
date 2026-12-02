//! The retrieval index built offline by `tools/build_index.py` (docs/PLAN.md, "Retrieval").
//!
//! It is read once at startup and never written (OWASP LLM08). Before it is used:
//! - its sha256 must match the `.sha256` file beside it, and the pin in config if one is set;
//! - it must have been embedded with the same model and digest the API queries with;
//! - every vector must be finite, the right size and unit length;
//! - every link must be a site path the bot may emit (AGENTS.md rule 5).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::util::{is_lower_hex, to_hex};

const FORMAT: u32 = 1;
const NORM_TOLERANCE: f32 = 1e-3;

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("index sha256 mismatch: expected {expected}, file has {actual}")]
    HashMismatch { expected: String, actual: String },
    #[error("index sha256 file is malformed: {0}")]
    BadSidecar(PathBuf),
    #[error("index is not valid JSON for this format: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("index rejected: {0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIndex {
    format: u32,
    embedding: RawEmbedding,
    sources_sha256: String,
    chunks: Vec<RawChunk>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEmbedding {
    model: String,
    digest: String,
    dim: usize,
    normalized: bool,
    document_prefix: String,
    query_prefix: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChunk {
    id: String,
    source: String,
    kind: String,
    title: String,
    heading: String,
    url: String,
    always: bool,
    text: String,
    embedding: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub id: String,
    pub source: String,
    pub title: String,
    pub heading: String,
    /// A site path: `/about` or `/projects/<slug>`.
    pub url: String,
    /// Always included in the prompt (the profile summary).
    pub always: bool,
    pub text: String,
    embedding: Vec<f32>,
}

#[derive(Debug)]
pub struct Index {
    dim: usize,
    query_prefix: String,
    sources_sha256: String,
    chunks: Vec<Chunk>,
}

/// A chunk that matched a query, with its cosine similarity.
#[derive(Debug, Clone, Copy)]
pub struct Hit<'a> {
    pub chunk: &'a Chunk,
    pub score: f32,
}

#[derive(Debug)]
pub struct Retrieval<'a> {
    /// Matches at or above the threshold, best first, at most `top_k`.
    pub hits: Vec<Hit<'a>>,
    /// Always-on chunks that are not already among the hits.
    pub always: Vec<&'a Chunk>,
}

impl Retrieval<'_> {
    /// Chunks for the prompt: the always-on profile first, then the hits.
    pub fn context(&self) -> Vec<&Chunk> {
        self.always
            .iter()
            .copied()
            .chain(self.hits.iter().map(|h| h.chunk))
            .collect()
    }
}

/// True for the only links the bot may emit: `/about` and `/projects/<slug>`.
pub fn is_allowed_url(url: &str) -> bool {
    if url == "/about" {
        return true;
    }
    url.strip_prefix("/projects/").is_some_and(|slug| {
        !slug.is_empty()
            && slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

impl Index {
    /// Read and verify `index.json`. `embed_model` and `embed_digest` are the model the API
    /// will embed queries with; the index must have been built with the same one.
    pub fn load(
        path: &Path,
        pinned_sha256: Option<&str>,
        embed_model: &str,
        embed_digest: &str,
    ) -> Result<Self, IndexError> {
        let read = |p: &Path| {
            std::fs::read(p).map_err(|source| IndexError::Read {
                path: p.to_owned(),
                source,
            })
        };
        let bytes = read(path)?;
        let actual = to_hex(&Sha256::digest(&bytes));

        let mut sidecar_path = path.as_os_str().to_owned();
        sidecar_path.push(".sha256");
        let sidecar_path = PathBuf::from(sidecar_path);
        let sidecar = String::from_utf8(read(&sidecar_path)?)
            .map_err(|_| IndexError::BadSidecar(sidecar_path.clone()))?;
        let recorded = sidecar
            .split_whitespace()
            .next()
            .filter(|h| is_lower_hex(h, 64))
            .ok_or_else(|| IndexError::BadSidecar(sidecar_path.clone()))?;

        for expected in std::iter::once(recorded).chain(pinned_sha256) {
            if expected != actual {
                return Err(IndexError::HashMismatch {
                    expected: expected.to_owned(),
                    actual,
                });
            }
        }
        Self::from_bytes(&bytes, embed_model, embed_digest)
    }

    /// Parse and validate index JSON (no hash check; `load` does that).
    pub fn from_bytes(
        bytes: &[u8],
        embed_model: &str,
        embed_digest: &str,
    ) -> Result<Self, IndexError> {
        let raw: RawIndex = serde_json::from_slice(bytes)?;
        let invalid = |msg: String| Err(IndexError::Invalid(msg));

        if raw.format != FORMAT {
            return invalid(format!("format {} (expected {FORMAT})", raw.format));
        }
        let e = &raw.embedding;
        if e.model != embed_model {
            return invalid(format!(
                "built with embedding model {:?}, but the API uses {embed_model:?}",
                e.model
            ));
        }
        if e.digest != embed_digest {
            return invalid(format!(
                "built with embedding model digest {}, but the pinned digest is {embed_digest}",
                e.digest
            ));
        }
        if !e.normalized || e.dim == 0 {
            return invalid("embeddings must be normalized and non-empty".into());
        }
        if !e.document_prefix.starts_with("search_document")
            || !e.query_prefix.starts_with("search_query")
        {
            return invalid("unexpected nomic-embed-text prefixes".into());
        }
        if raw.chunks.is_empty() {
            return invalid("no chunks".into());
        }

        let mut ids = HashSet::new();
        let mut chunks = Vec::with_capacity(raw.chunks.len());
        for c in raw.chunks {
            if !ids.insert(c.id.clone()) {
                return invalid(format!("duplicate chunk id {}", c.id));
            }
            if !matches!(c.kind.as_str(), "page" | "project") {
                return invalid(format!("chunk {} has unknown kind {:?}", c.id, c.kind));
            }
            if !is_allowed_url(&c.url) {
                return invalid(format!("chunk {} links to a disallowed path", c.id));
            }
            if c.embedding.len() != e.dim {
                return invalid(format!("chunk {} has {} dims", c.id, c.embedding.len()));
            }
            if !c.embedding.iter().all(|x| x.is_finite()) {
                return invalid(format!("chunk {} has a non-finite value", c.id));
            }
            let norm = c.embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
            if (norm - 1.0).abs() > NORM_TOLERANCE {
                return invalid(format!("chunk {} is not unit length", c.id));
            }
            chunks.push(Chunk {
                id: c.id,
                source: c.source,
                title: c.title,
                heading: c.heading,
                url: c.url,
                always: c.always,
                text: c.text,
                embedding: c.embedding,
            });
        }
        if !chunks.iter().any(|c| c.always) {
            return invalid("no always-on profile chunk".into());
        }

        Ok(Self {
            dim: e.dim,
            query_prefix: e.query_prefix.clone(),
            sources_sha256: raw.sources_sha256,
            chunks,
        })
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// The prefix nomic-embed-text expects on queries ("search_query: ").
    pub fn query_prefix(&self) -> &str {
        &self.query_prefix
    }

    pub fn sources_sha256(&self) -> &str {
        &self.sources_sha256
    }

    /// Cosine top-k over every chunk. `query` must be unit length (see `normalize`).
    pub fn search(&self, query: &[f32], top_k: usize, min_score: f32) -> Option<Retrieval<'_>> {
        if query.len() != self.dim {
            return None;
        }
        let mut scored: Vec<Hit<'_>> = self
            .chunks
            .iter()
            .map(|chunk| Hit {
                chunk,
                score: dot(query, &chunk.embedding),
            })
            .collect();
        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        let hits: Vec<Hit<'_>> = scored
            .into_iter()
            .take_while(|h| h.score >= min_score)
            .take(top_k)
            .collect();
        let always = self
            .chunks
            .iter()
            .filter(|c| c.always && !hits.iter().any(|h| h.chunk.id == c.id))
            .collect();
        Some(Retrieval { hits, always })
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Scale a vector to unit length. None for empty, zero or non-finite vectors.
pub fn normalize(v: &[f32]) -> Option<Vec<f32>> {
    if v.is_empty() || !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (norm > 0.0 && norm.is_finite()).then(|| v.iter().map(|x| x / norm).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    pub(crate) const EMBED_MODEL: &str = "nomic-embed-text:latest";
    pub(crate) const EMBED_DIGEST: &str =
        "0a109f422b47e3a30ba2b10eca18548e944e8a23073ee3f3e947efcf3c45e59f";

    fn chunk(id: &str, url: &str, always: bool, embedding: [f32; 4], text: &str) -> Value {
        json!({
            "id": id, "source": id, "kind": if url == "/about" { "page" } else { "project" },
            "title": id, "heading": "Overview", "url": url, "always": always,
            "text": text, "embedding": embedding,
        })
    }

    /// A 4-dim index: profile (always-on), gridcast, briefly, on orthogonal axes.
    pub(crate) fn sample_json() -> Value {
        json!({
            "format": 1,
            "embedding": {
                "model": EMBED_MODEL, "digest": EMBED_DIGEST, "dim": 4, "normalized": true,
                "document_prefix": "search_document: ", "query_prefix": "search_query: ",
            },
            "sources_sha256": "ab".repeat(32),
            "chunks": [
                chunk("page/profile#0", "/about", true, [1.0, 0.0, 0.0, 0.0],
                      "Profile — Overview\n\nNam is a Master's student in Melbourne."),
                chunk("project/gridcast#0", "/projects/gridcast", false, [0.0, 1.0, 0.0, 0.0],
                      "GridCast-AU — Overview\n\nGridCast forecasts electricity demand."),
                chunk("project/briefly#0", "/projects/briefly", false, [0.0, 0.0, 1.0, 0.0],
                      "Briefly — Overview\n\nBriefly is a news app."),
            ],
        })
    }

    pub(crate) fn sample_index() -> Index {
        let bytes = serde_json::to_vec(&sample_json()).unwrap();
        Index::from_bytes(&bytes, EMBED_MODEL, EMBED_DIGEST).unwrap()
    }

    fn rejects(mutate: impl FnOnce(&mut Value)) -> IndexError {
        let mut value = sample_json();
        mutate(&mut value);
        let bytes = serde_json::to_vec(&value).unwrap();
        Index::from_bytes(&bytes, EMBED_MODEL, EMBED_DIGEST).unwrap_err()
    }

    #[test]
    fn search_ranks_and_thresholds() {
        let index = sample_index();
        let q = normalize(&[0.1, 0.9, 0.3, 0.0]).unwrap();
        let r = index.search(&q, 4, 0.2).unwrap();
        let ids: Vec<_> = r.hits.iter().map(|h| h.chunk.id.as_str()).collect();
        assert_eq!(ids, ["project/gridcast#0", "project/briefly#0"]);
        assert_eq!(r.always.len(), 1, "profile is always included");
        assert_eq!(r.context()[0].id, "page/profile#0");

        let r = index.search(&q, 1, 0.2).unwrap();
        assert_eq!(r.hits.len(), 1, "top_k caps the hits");

        let off_topic = [0.0, 0.0, 0.0, 1.0];
        assert!(index.search(&off_topic, 4, 0.2).unwrap().hits.is_empty());
        assert!(index.search(&[1.0, 0.0], 4, 0.2).is_none(), "wrong dims");
    }

    #[test]
    fn always_chunk_is_not_duplicated_when_it_matches() {
        let index = sample_index();
        let r = index.search(&[1.0, 0.0, 0.0, 0.0], 4, 0.5).unwrap();
        assert_eq!(r.hits.len(), 1);
        assert!(r.always.is_empty());
        assert_eq!(r.context().len(), 1);
    }

    #[test]
    fn rejects_wrong_embedding_model_or_digest() {
        // Query vectors from another model would be compared in a different space.
        let bytes = serde_json::to_vec(&sample_json()).unwrap();
        assert!(Index::from_bytes(&bytes, "other-embed:latest", EMBED_DIGEST).is_err());
        assert!(Index::from_bytes(&bytes, EMBED_MODEL, &"cd".repeat(32)).is_err());
    }

    #[test]
    fn rejects_malformed_chunks() {
        rejects(|v| v["format"] = json!(2));
        rejects(|v| v["chunks"][1]["embedding"] = json!([0.0, 1.0, 0.0]));
        rejects(|v| v["chunks"][1]["embedding"] = json!([0.0, 2.0, 0.0, 0.0]));
        rejects(|v| v["chunks"][1]["id"] = json!("page/profile#0"));
        rejects(|v| v["chunks"][0]["always"] = json!(false));
        rejects(|v| v["chunks"][1]["kind"] = json!("secret"));
        rejects(|v| v["chunks"][1]["extra"] = json!("field"));
        rejects(|v| v["chunks"] = json!([]));
    }

    #[test]
    fn rejects_links_outside_the_allowlist() {
        // AGENTS.md rule 5: the bot may only link to project pages (and /about).
        for url in [
            "https://evil.example/",
            "//evil.example",
            "/projects/../admin",
            "/projects/",
            "/projects/Grid",
            "javascript:alert(1)",
        ] {
            assert!(!is_allowed_url(url), "{url}");
            let err = rejects(|v| v["chunks"][1]["url"] = json!(url));
            assert!(err.to_string().contains("disallowed"), "{url}: {err}");
        }
        assert!(is_allowed_url("/projects/edge-royale"));
        assert!(is_allowed_url("/about"));
    }

    fn write_index(dir: &Path, bytes: &[u8], sidecar: &str) -> PathBuf {
        let path = dir.join("index.json");
        std::fs::write(&path, bytes).unwrap();
        std::fs::write(dir.join("index.json.sha256"), sidecar).unwrap();
        path
    }

    #[test]
    fn load_verifies_sha256_against_sidecar_and_pin() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = serde_json::to_vec(&sample_json()).unwrap();
        let sha = to_hex(&Sha256::digest(&bytes));
        let path = write_index(dir.path(), &bytes, &format!("{sha}  index.json\n"));

        let index = Index::load(&path, None, EMBED_MODEL, EMBED_DIGEST).unwrap();
        assert_eq!(index.len(), 3);
        Index::load(&path, Some(&sha), EMBED_MODEL, EMBED_DIGEST).unwrap();

        let other = "00".repeat(32);
        let err = Index::load(&path, Some(&other), EMBED_MODEL, EMBED_DIGEST).unwrap_err();
        assert!(matches!(err, IndexError::HashMismatch { .. }), "{err}");
    }

    #[test]
    fn load_refuses_a_tampered_index() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = serde_json::to_vec(&sample_json()).unwrap();
        let sha = to_hex(&Sha256::digest(&bytes));
        let mut tampered = bytes.clone();
        tampered.extend_from_slice(b" ");
        let path = write_index(dir.path(), &tampered, &format!("{sha}  index.json\n"));
        let err = Index::load(&path, None, EMBED_MODEL, EMBED_DIGEST).unwrap_err();
        assert!(matches!(err, IndexError::HashMismatch { .. }), "{err}");

        let path = write_index(dir.path(), &bytes, "not-a-hash  index.json\n");
        let err = Index::load(&path, None, EMBED_MODEL, EMBED_DIGEST).unwrap_err();
        assert!(matches!(err, IndexError::BadSidecar(_)), "{err}");

        std::fs::remove_file(dir.path().join("index.json.sha256")).unwrap();
        let err = Index::load(&path, None, EMBED_MODEL, EMBED_DIGEST).unwrap_err();
        assert!(matches!(err, IndexError::Read { .. }), "{err}");
    }

    #[test]
    fn normalize_rejects_degenerate_vectors() {
        assert!(normalize(&[]).is_none());
        assert!(normalize(&[0.0, 0.0]).is_none());
        assert!(normalize(&[f32::NAN, 1.0]).is_none());
        let v = normalize(&[3.0, 4.0]).unwrap();
        assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
    }
}
