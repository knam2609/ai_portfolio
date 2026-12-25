"""Tests for tools/build_index.py: chunking, determinism, the lint gate and loopback-only Ollama."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import build_index
import kb_lint
import pytest

PROFILE = """# Profile

Sam is an example engineer.

## Interests

Forecasting and evaluation.
"""

PROJECT = """---
title: Example Project
tagline: A short example.
highlights:
  - value: "1"
    label: first
  - value: "2"
    label: second
  - value: "3"
    label: third
summary: An example project.
stack: [Python, Rust]
links:
  demo: https://example.org/
  repo: https://github.com/example/example
featured: true
status: Complete.
---

## What it is

First section.

## Results

Second section.
"""

PRIVATE_PROJECT = PROJECT.replace(
    "links:\n  demo: https://example.org/\n  repo: https://github.com/example/example\n",
    "links: {}\n",
)


def make_kb(tmp_path: Path, files: dict[str, str]) -> Path:
    kb = tmp_path / "knowledge"
    for rel, text in files.items():
        p = kb / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")
    return kb


def fake_embed(texts):
    """Deterministic 4-d vectors derived from the text, so tests need no Ollama."""
    out = []
    for text in texts:
        d = hashlib.sha256(text.encode()).digest()
        out.append([d[0] + 1.0, d[1] + 1.0, d[2] + 1.0, d[3] + 1.0])
    return out


def run(tmp_path: Path, kb: Path, *extra: str, embedder=fake_embed) -> tuple[int, Path]:
    out = tmp_path / "dist"
    denylist = tmp_path / "terms.txt"
    if not denylist.exists():
        denylist.write_text("# none\n", encoding="utf-8")
    argv = ["--kb", str(kb), "--out", str(out), "--denylist", str(denylist), *extra]
    return build_index.main(argv, embedder=embedder), out


# --- Chunking ---------------------------------------------------------------------------


def test_page_chunks_by_heading_with_overview(tmp_path):
    kb = make_kb(tmp_path, {"profile.md": PROFILE})
    chunks = build_index.chunk_file(kb / "profile.md", "page")
    assert [(c.heading, c.always) for c in chunks] == [("Overview", True), ("Interests", False)]
    # The header names whose page it is, so questions that name Nam find short sections.
    assert chunks[0].text == "Nam's profile — Overview\n\nSam is an example engineer."
    assert chunks[0].url == "/about"
    assert [c.id for c in chunks] == ["page/profile#0", "page/profile#1"]


def test_project_card_names_links_but_not_urls(tmp_path):
    kb = make_kb(tmp_path, {"projects/example.md": PROJECT})
    chunks = build_index.chunk_file(kb / "projects" / "example.md", "project")
    card = chunks[0]
    assert card.heading == "Overview"
    assert card.url == "/projects/example"
    assert card.text.startswith("Example Project, a project by Nam — Overview\n\nProject: Example")
    assert "Links on its page: GitHub repository, live demo." in card.text
    assert "Stack: Python, Rust" in card.text
    assert "https://" not in card.text
    assert [c.heading for c in chunks] == ["Overview", "What it is", "Results"]
    assert not any(c.always for c in chunks)


def test_private_project_card_says_code_is_private(tmp_path):
    kb = make_kb(tmp_path, {"projects/example.md": PRIVATE_PROJECT})
    card = build_index.chunk_file(kb / "projects" / "example.md", "project")[0]
    assert "the code is private" in card.text


def test_headings_inside_code_fences_are_not_sections(tmp_path):
    text = "# Page\n\nIntro.\n\n```\n## not a heading\n```\n\n## Real\n\nBody.\n"
    kb = make_kb(tmp_path, {"page.md": text})
    headings = [c.heading for c in build_index.chunk_file(kb / "page.md", "page")]
    assert headings == ["Overview", "Real"]


def test_long_sections_split_at_paragraphs():
    paragraphs = [("word " * 100).strip() for _ in range(5)]  # ~500 chars each
    parts = build_index._split_long("\n\n".join(paragraphs), limit=1100)
    assert len(parts) == 3
    assert all(len(p) <= 1100 for p in parts)
    assert "\n\n".join(parts).split() == "\n\n".join(paragraphs).split()


def test_readme_and_snapshots_are_not_indexed(tmp_path):
    kb = make_kb(
        tmp_path,
        {
            "profile.md": PROFILE,
            "README.md": "# Rules\n\nEditor notes.\n",
            "projects/example.md": PROJECT,
        },
    )
    sources = {c.source for c in build_index.collect_chunks(kb)}
    assert sources == {"profile", "example"}


def test_missing_profile_overview_is_an_error(tmp_path):
    kb = make_kb(tmp_path, {"projects/example.md": PROJECT})
    with pytest.raises(build_index.BuildError, match="always-on"):
        build_index.collect_chunks(kb)


# --- Build output ------------------------------------------------------------------------


def test_build_writes_index_and_matching_sha256(tmp_path):
    kb = make_kb(tmp_path, {"profile.md": PROFILE, "projects/example.md": PROJECT})
    status, out = run(tmp_path, kb)
    assert status == 0
    data = (out / "index.json").read_bytes()
    digest, name = (out / "index.json.sha256").read_text().split()
    assert name == "index.json"
    assert digest == hashlib.sha256(data).hexdigest()
    assert (out / "index.json").stat().st_mode & 0o777 == 0o644
    assert not list(out.glob(".*"))  # no temp files left behind

    index = json.loads(data)
    assert index["format"] == 1
    assert index["embedding"]["dim"] == 4
    assert index["embedding"]["query_prefix"] == "search_query: "
    assert index["sources_sha256"] == build_index.sources_digest(kb)
    for chunk in index["chunks"]:
        norm = sum(x * x for x in chunk["embedding"]) ** 0.5
        assert abs(norm - 1) < 1e-5
    assert sum(c["always"] for c in index["chunks"]) == 1


def test_documents_are_embedded_with_the_document_prefix(tmp_path):
    seen: list[str] = []

    def spy(texts):
        seen.extend(texts)
        return fake_embed(texts)

    kb = make_kb(tmp_path, {"profile.md": PROFILE})
    assert run(tmp_path, kb, embedder=spy)[0] == 0
    assert seen and all(t.startswith("search_document: ") for t in seen)


def test_build_is_deterministic(tmp_path):
    kb = make_kb(tmp_path, {"profile.md": PROFILE, "projects/example.md": PROJECT})
    status, out = run(tmp_path, kb)
    first = (out / "index.json").read_bytes()
    status2, out2 = run(tmp_path, kb)
    assert status == status2 == 0
    assert (out2 / "index.json").read_bytes() == first


def test_lint_findings_block_the_build(tmp_path):
    leaky = PROFILE + "\nWrite to someone@example.com.\n"
    kb = make_kb(tmp_path, {"profile.md": leaky})
    status, out = run(tmp_path, kb)
    assert status == 1
    assert not out.exists()


def test_denylist_terms_block_the_build(tmp_path):
    kb = make_kb(tmp_path, {"profile.md": PROFILE})
    (tmp_path / "terms.txt").write_text("example engineer\n", encoding="utf-8")
    status, out = run(tmp_path, kb)
    assert status == 1
    assert not out.exists()


def test_require_denylist_is_passed_to_lint(tmp_path, monkeypatch):
    monkeypatch.delenv(kb_lint.DENYLIST_ENV, raising=False)
    monkeypatch.setattr(kb_lint, "DEFAULT_DENYLIST", tmp_path / "absent.txt")
    kb = make_kb(tmp_path, {"profile.md": PROFILE})
    argv = ["--kb", str(kb), "--out", str(tmp_path / "dist"), "--require-denylist"]
    assert build_index.main(argv, embedder=fake_embed) == 2


@pytest.mark.parametrize(
    "vectors",
    [
        lambda texts: [[1.0, 0.0]] * (len(texts) - 1),  # too few
        lambda texts: [[1.0, 0.0]] + [[1.0, 0.0, 0.0]] * (len(texts) - 1),  # mixed dims
        lambda texts: [[0.0, 0.0]] * len(texts),  # zero vector
        lambda texts: [[float("nan"), 1.0]] * len(texts),  # non-finite
    ],
)
def test_bad_embeddings_are_rejected(tmp_path, vectors):
    kb = make_kb(tmp_path, {"profile.md": PROFILE})
    status, out = run(tmp_path, kb, embedder=vectors)
    assert status == 2
    assert not (out / "index.json").exists()


def test_real_knowledge_base_chunks():
    chunks = build_index.collect_chunks(kb_lint.DEFAULT_KB)
    assert sum(c.always for c in chunks) == 1
    assert len({c.id for c in chunks}) == len(chunks)
    assert not any("https://" in c.text for c in chunks if c.heading == "Overview")
    assert all(len(c.text) <= build_index.MAX_CHUNK_CHARS + 200 for c in chunks)


# --- Ollama address ----------------------------------------------------------------------


@pytest.mark.parametrize(
    "url", ["http://127.0.0.1:11434", "http://localhost:11434/", "http://[::1]:11434"]
)
def test_loopback_ollama_is_accepted(url):
    assert build_index.check_loopback(url) == url.rstrip("/")


@pytest.mark.parametrize(
    "url",
    [
        "http://10.0.0.5:11434",
        "http://ollama.example.com:11434",
        "https://127.0.0.1.example.com",
        "file:///etc/passwd",
        "http://user:pw@127.0.0.1:11434",
        "http://127.0.0.1:11434?x=1",
    ],
)
def test_non_loopback_ollama_is_refused(url):
    with pytest.raises(build_index.BuildError):
        build_index.check_loopback(url)


def test_non_loopback_ollama_exits_2_without_writing(tmp_path):
    kb = make_kb(tmp_path, {"profile.md": PROFILE})
    status, out = run(tmp_path, kb, "--ollama", "http://192.0.2.1:11434", embedder=None)
    assert status == 2
    assert not out.exists()
