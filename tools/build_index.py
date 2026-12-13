"""Build the chatbot's retrieval index from knowledge/ (docs/PLAN.md, "Retrieval").

The knowledge base is linted first, and a knowledge base with findings is never indexed.
The public pages are split into chunks at their "##" headings, each chunk is embedded with
nomic-embed-text through the local Ollama, and the result is written to
knowledge/dist/index.json with a sha256 file beside it. The API checks that hash when it
loads the index, and it never writes to the index.

The output is deterministic, with no timestamps and a fixed chunk order, so the same
knowledge base and embedding model always give a byte-identical index.

Each chunk starts with a header naming whose page it is ("Nam's education — Certification",
"GridCast-AU, a project by Nam — Results"). Visitors' questions name Nam, and without
the name a short section such as Certification ranked below long ones that mention him
often (measured with tools/chat_eval.py on 2026-12-13: rank 15 before, 1 after).

Only the pages are indexed: knowledge/README.md (rules for editors) and the snapshot images
are not. Chunks name the links a project page has but not their URLs, because the bot may
only link to project pages (AGENTS.md rule 5).

Ollama must be on loopback (AGENTS.md rule 6); any other address is refused.

Usage:
    uv run python tools/build_index.py [--kb DIR] [--out DIR] [--ollama URL] [--model NAME]
                                       [--denylist FILE] [--require-denylist]

Exit codes: 0 built, 1 knowledge-base lint findings, 2 configuration or Ollama error.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import sys
import tempfile
import urllib.error
import urllib.request
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import urlsplit

import kb_lint
import yaml

INDEX_FORMAT = 1
DEFAULT_OUT = kb_lint.DEFAULT_KB / "dist"
INDEX_NAME = "index.json"
DEFAULT_OLLAMA = "http://127.0.0.1:11434"
DEFAULT_MODEL = "nomic-embed-text"
DOCUMENT_PREFIX = "search_document: "
QUERY_PREFIX = "search_query: "
MAX_CHUNK_CHARS = 1500
EMBED_BATCH = 16
HTTP_TIMEOUT_S = 120
LOOPBACK_HOSTS = {"127.0.0.1", "localhost", "::1"}
SKIP_PAGES = {"README.md"}
ALWAYS_ON = ("profile", "Overview")
# Who the knowledge base is about, named in every chunk header.
SUBJECT = "Nam"
LINK_NAMES = {
    "repo": "GitHub repository",
    "demo": "live demo",
    "page": "project website",
    "play": "playable version",
}

HEADING_RE = re.compile(r"^(#{1,2})\s+(.+?)\s*#*\s*$")


class BuildError(Exception):
    """A configuration or Ollama problem (exit code 2)."""


@dataclass(frozen=True)
class Chunk:
    id: str
    source: str
    kind: str
    title: str
    heading: str
    url: str
    always: bool
    text: str


# --- Chunking ----------------------------------------------------------------------------


def _sections(body: str) -> tuple[str | None, list[tuple[str, str]]]:
    """Split a markdown body into (H1 title or None, [(heading, text), ...]).

    Text before the first "##" heading becomes an "Overview" section. Headings inside
    fenced code are ignored.
    """
    title: str | None = None
    sections: list[tuple[str, list[str]]] = [("Overview", [])]
    in_fence = False
    for line in body.split("\n"):
        if kb_lint.FENCE_RE.match(line):
            in_fence = not in_fence
        match = None if in_fence else HEADING_RE.match(line)
        if match and len(match.group(1)) == 1 and title is None:
            title = match.group(2)
        elif match and len(match.group(1)) == 2:
            sections.append((match.group(2), []))
        else:
            sections[-1][1].append(line)
    out = [(heading, "\n".join(lines).strip()) for heading, lines in sections]
    return title, [(heading, text) for heading, text in out if text]


def _split_long(text: str, limit: int = MAX_CHUNK_CHARS) -> list[str]:
    """Split text at blank lines so each part is at most `limit` characters where possible.

    A single paragraph longer than the limit is kept whole rather than cut mid-sentence.
    """
    if len(text) <= limit:
        return [text]
    parts: list[str] = []
    current = ""
    for paragraph in re.split(r"\n\s*\n", text):
        paragraph = paragraph.strip()
        if not paragraph:
            continue
        candidate = f"{current}\n\n{paragraph}" if current else paragraph
        if current and len(candidate) > limit:
            parts.append(current)
            current = paragraph
        else:
            current = candidate
    if current:
        parts.append(current)
    return parts


def _project_card(meta: dict) -> str:
    lines = [f"Project: {meta['title']}", f"Summary: {meta['summary']}"]
    if meta.get("status"):
        lines.append(f"Status: {meta['status']}")
    if meta.get("stack"):
        lines.append("Stack: " + ", ".join(str(s) for s in meta["stack"]))
    links = meta.get("links") or {}
    named = [LINK_NAMES[k] for k in sorted(links, key=list(LINK_NAMES).index)]
    if named:
        lines.append("Links on its page: " + ", ".join(named) + ".")
    else:
        lines.append("Links on its page: none; the code is private.")
    if meta.get("featured"):
        lines.append("Featured on the home page.")
    return "\n".join(lines)


def chunk_file(path: Path, kind: str) -> list[Chunk]:
    """Chunk one knowledge page. `kind` is "page" or "project"."""
    slug = path.stem
    text = path.read_text(encoding="utf-8")
    frontmatter, body_start = kb_lint._split_frontmatter(text)
    body = "\n".join(text.split("\n")[body_start - 1 :]) if frontmatter is not None else text
    h1, sections = _sections(body)

    url = f"/projects/{slug}" if kind == "project" else "/about"
    pieces: list[tuple[str, str]] = []
    if kind == "project":
        meta = yaml.safe_load(frontmatter or "") or {}
        title = str(meta.get("title") or slug)
        pieces.append(("Overview", _project_card(meta)))
    else:
        title = h1 or slug.replace("-", " ").title()
    for heading, section in sections:
        pieces.extend((heading, part) for part in _split_long(section))

    if kind == "project":
        label = f"{title}, a project by {SUBJECT}"
    else:
        label = f"{SUBJECT}'s {title[:1].lower()}{title[1:]}"
    chunks: list[Chunk] = []
    for n, (heading, part) in enumerate(pieces):
        chunks.append(
            Chunk(
                id=f"{kind}/{slug}#{n}",
                source=slug,
                kind=kind,
                title=title,
                heading=heading,
                url=url,
                always=(slug, heading) == ALWAYS_ON and kind == "page",
                text=f"{label} — {heading}\n\n{part}",
            )
        )
    return chunks


def collect_chunks(kb: Path) -> list[Chunk]:
    pages = sorted(p for p in kb.glob("*.md") if p.name not in SKIP_PAGES)
    projects = sorted((kb / "projects").glob("*.md"))
    chunks: list[Chunk] = []
    for path in pages:
        chunks.extend(chunk_file(path, "page"))
    for path in projects:
        chunks.extend(chunk_file(path, "project"))
    if not any(c.always for c in chunks):
        raise BuildError("profile.md has no overview text for the always-on profile chunk")
    return chunks


def sources_digest(kb: Path) -> str:
    """sha256 over every indexed file's path and bytes, so the index names its inputs."""
    h = hashlib.sha256()
    files = sorted(p for p in kb.glob("*.md") if p.name not in SKIP_PAGES)
    files += sorted((kb / "projects").glob("*.md"))
    for path in files:
        rel = path.relative_to(kb).as_posix().encode()
        data = path.read_bytes()
        h.update(len(rel).to_bytes(4, "big") + rel + len(data).to_bytes(8, "big") + data)
    return h.hexdigest()


# --- Embedding ---------------------------------------------------------------------------


Embedder = Callable[[Sequence[str]], list[list[float]]]


def check_loopback(url: str) -> str:
    parts = urlsplit(url)
    if parts.scheme != "http" or parts.hostname not in LOOPBACK_HOSTS:
        raise BuildError(f"Ollama URL must be http on loopback (AGENTS.md rule 6): {url}")
    if parts.username or parts.password or parts.query or parts.fragment:
        raise BuildError("Ollama URL must not carry credentials, a query or a fragment")
    return url.rstrip("/")


def _ollama_json(url: str, payload: dict | None = None) -> dict:
    """GET (no payload) or POST JSON to Ollama. Callers pass only loopback-checked URLs."""
    data = None if payload is None else json.dumps(payload).encode()
    headers = {} if payload is None else {"Content-Type": "application/json"}
    method = "GET" if payload is None else "POST"
    request = urllib.request.Request(url, data=data, headers=headers, method=method)  # noqa: S310
    try:
        with urllib.request.urlopen(request, timeout=HTTP_TIMEOUT_S) as response:  # noqa: S310
            return json.loads(response.read())
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
        raise BuildError(f"Ollama request failed: {url}: {exc}") from exc


def ollama_model_digest(base: str, model: str) -> tuple[str, str]:
    """Return (resolved model name, digest) for an installed Ollama model."""
    tags = _ollama_json(f"{base}/api/tags")
    wanted = {model, f"{model}:latest"} if ":" not in model else {model}
    for entry in tags.get("models", []):
        if entry.get("name") in wanted or entry.get("model") in wanted:
            return str(entry.get("name")), str(entry.get("digest"))
    raise BuildError(f"Ollama model {model!r} is not installed (run: ollama pull {model})")


def ollama_embedder(base: str, model: str) -> Embedder:
    def embed(texts: Sequence[str]) -> list[list[float]]:
        out: list[list[float]] = []
        for i in range(0, len(texts), EMBED_BATCH):
            batch = list(texts[i : i + EMBED_BATCH])
            reply = _ollama_json(f"{base}/api/embed", {"model": model, "input": batch})
            vectors = reply.get("embeddings")
            if not isinstance(vectors, list) or len(vectors) != len(batch):
                raise BuildError("Ollama returned the wrong number of embeddings")
            out.extend(vectors)
        return out

    return embed


def normalize(vector: Sequence[float]) -> list[float]:
    if not vector or not all(isinstance(x, int | float) and math.isfinite(x) for x in vector):
        raise BuildError("embedding has missing or non-finite values")
    norm = math.sqrt(sum(x * x for x in vector))
    if norm == 0:
        raise BuildError("embedding has zero length")
    return [round(x / norm, 6) for x in vector]


# --- Build -------------------------------------------------------------------------------


def build_index(kb: Path, embed: Embedder, model_name: str, model_digest: str) -> dict:
    chunks = collect_chunks(kb)
    vectors = embed([DOCUMENT_PREFIX + c.text for c in chunks])
    if len(vectors) != len(chunks):
        raise BuildError("embedder returned the wrong number of vectors")
    normalized = [normalize(v) for v in vectors]
    dims = {len(v) for v in normalized}
    if len(dims) != 1:
        raise BuildError("embeddings have inconsistent dimensions")
    return {
        "format": INDEX_FORMAT,
        "embedding": {
            "model": model_name,
            "digest": model_digest,
            "dim": dims.pop(),
            "normalized": True,
            "document_prefix": DOCUMENT_PREFIX,
            "query_prefix": QUERY_PREFIX,
        },
        "sources_sha256": sources_digest(kb),
        "chunks": [
            {
                "id": c.id,
                "source": c.source,
                "kind": c.kind,
                "title": c.title,
                "heading": c.heading,
                "url": c.url,
                "always": c.always,
                "text": c.text,
                "embedding": v,
            }
            for c, v in zip(chunks, normalized, strict=True)
        ],
    }


def serialize(index: dict) -> bytes:
    return (
        json.dumps(index, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n"
    ).encode()


def write_index(out_dir: Path, data: bytes) -> str:
    """Write index.json and index.json.sha256 atomically; return the hex digest."""
    out_dir.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256(data).hexdigest()
    for name, content in (
        (INDEX_NAME, data),
        (f"{INDEX_NAME}.sha256", f"{digest}  {INDEX_NAME}\n".encode()),
    ):
        fd, tmp = tempfile.mkstemp(dir=out_dir, prefix=f".{name}.")
        try:
            with os.fdopen(fd, "wb") as handle:
                handle.write(content)
            os.chmod(tmp, 0o644)  # public content; the API's service user must read it
            os.replace(tmp, out_dir / name)
        except BaseException:
            Path(tmp).unlink(missing_ok=True)
            raise
    return digest


def main(argv: list[str] | None = None, embedder: Embedder | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--kb", default=str(kb_lint.DEFAULT_KB), help="knowledge directory")
    parser.add_argument("--out", default=str(DEFAULT_OUT), help="output directory")
    parser.add_argument("--ollama", default=DEFAULT_OLLAMA, help="Ollama base URL (loopback only)")
    parser.add_argument("--model", default=DEFAULT_MODEL, help="embedding model")
    parser.add_argument("--denylist", help=f"private terms file (or ${kb_lint.DENYLIST_ENV})")
    parser.add_argument("--require-denylist", action="store_true", help="fail without a denylist")
    args = parser.parse_args(argv)

    kb = Path(args.kb).resolve()
    lint_args = ["--kb", str(kb)]
    if args.denylist:
        lint_args += ["--denylist", args.denylist]
    if args.require_denylist:
        lint_args.append("--require-denylist")
    lint_status = kb_lint.main(lint_args)
    if lint_status != 0:
        print("build_index: knowledge base did not pass kb_lint; nothing written", file=sys.stderr)
        return lint_status

    try:
        if embedder is None:
            base = check_loopback(args.ollama)
            model_name, digest = ollama_model_digest(base, args.model)
            embedder = ollama_embedder(base, model_name)
        else:
            model_name, digest = args.model, "test"
        index = build_index(kb, embedder, model_name, digest)
    except BuildError as exc:
        print(f"build_index: {exc}", file=sys.stderr)
        return 2

    sha = write_index(Path(args.out).resolve(), serialize(index))
    print(
        f"build_index: {len(index['chunks'])} chunks, dim {index['embedding']['dim']}, "
        f"model {model_name}, sha256 {sha[:12]}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
