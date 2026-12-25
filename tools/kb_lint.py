"""Lint knowledge/ before it is indexed, rendered or merged (AGENTS.md rule 1).

Everything in knowledge/ is public, because the chatbot can be tricked into repeating any
of it. This script fails if a file contains personal-data patterns, a term from the private
denylist, hidden characters, raw HTML, or (for project files) bad frontmatter.

Snapshot images in knowledge/snapshots/<slug>/ are checked too. Pixels can't be scanned
for text, so every image must also be looked at by a person before it is committed. This
script rejects image metadata (EXIF can hold GPS position, device and author), unknown file
types, oversized files, and SVG that could run script or load anything external.

Findings never echo the matched text: CI logs may be public, and echoing a leak in the
log would leak it again. Each finding gives the file, the line and the rule.

Usage:
    uv run python tools/kb_lint.py [--kb DIR] [--denylist FILE] [--require-denylist]

Exit codes: 0 clean, 1 findings, 2 configuration error.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
import unicodedata
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_KB = REPO_ROOT / "knowledge"
DEFAULT_DENYLIST = REPO_ROOT / "private_terms.txt"
DENYLIST_ENV = "KB_PRIVATE_TERMS_FILE"
SKIP_DIRS = {"dist"}

SLUG_RE = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
LINK_KEYS = {"repo", "demo", "page", "play"}
LINK_RE = re.compile(r"https://[^\s<>\"'`]+|/(?:[a-z0-9_-]+/)*[a-z0-9_-]*")
PROJECT_KEYS = {"title", "tagline", "highlights", "summary", "stack", "links", "featured", "status"}
OPTIONAL_PROJECT_KEYS = {"snapshots"}
SNAPSHOT_DIR = "snapshots"
SNAPSHOT_FILE_RE = re.compile(r"[a-z0-9]+(?:[-_][a-z0-9]+)*\.(?:png|jpe?g|webp|svg)")
IMAGE_EXTS = {".png", ".jpg", ".jpeg", ".webp", ".svg"}
MAX_IMAGE_BYTES = 1024 * 1024
MAX_ALT_CHARS = 250
# The short copy a visitor sees first. The limits keep it short.
MAX_TAGLINE_CHARS = 90
HIGHLIGHT_COUNT = 3
MAX_HIGHLIGHT_VALUE_CHARS = 12
MAX_HIGHLIGHT_LABEL_CHARS = 80


@dataclass(frozen=True, order=True)
class Finding:
    path: str
    line: int
    rule: str
    detail: str = ""

    def __str__(self) -> str:
        suffix = f" ({self.detail})" if self.detail else ""
        return f"{self.path}:{self.line}: {self.rule}{suffix}"


# --- Personal-data patterns -------------------------------------------------------------
# Each runs on NFKC-normalised text, so full-width digits and similar tricks are caught.

EMAIL_RE = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}")
OBFUSCATED_EMAIL_RE = re.compile(
    r"[\w.+-]+\s*[\[({]\s*at\s*[\])}]\s*[\w-]+\s*[\[({]\s*dot\s*[\])}]\s*[A-Za-z]{2,}",
    re.IGNORECASE,
)
# Phone numbers, tax file numbers, account IDs, card numbers: any run of 9+ digits that
# may be broken up by spaces, dots, dashes or brackets. Thousands separators (commas)
# end a run, so figures like 63,378,240 are fine.
DIGIT_RUN_RE = re.compile(r"(?<![\w.,])\+?\(?\d[\d \t().-]{7,30}\d(?![\w,]|\.\d)")
PLAIN_DECIMAL_RE = re.compile(r"\d+\.\d+")
STREET_RE = re.compile(
    r"\b(?:\d+[A-Za-z]?/)?\d{1,5}[A-Za-z]?\s+(?:[A-Z][a-z]+\s+){1,3}"
    r"(?:Street|St|Road|Rd|Avenue|Ave|Drive|Dr|Court|Ct|Lane|Ln|Place|Pl|Crescent|Cres|"
    r"Boulevard|Blvd|Parade|Pde|Terrace|Tce|Highway|Hwy|Grove|Gr|Square|Sq)\b"
)
STATE_POSTCODE_RE = re.compile(r"\b(?:VIC|NSW|QLD|SA|WA|TAS|NT|ACT)\s+\d{4}\b")
IPV4_RE = re.compile(r"(?<![\d.])(?:\d{1,3}\.){3}\d{1,3}(?![\d.])")


def _pii_findings(text: str) -> Iterable[tuple[int, str]]:
    """Yield (offset, rule) for each personal-data pattern in normalised text."""
    for m in EMAIL_RE.finditer(text):
        yield m.start(), "email-address"
    for m in OBFUSCATED_EMAIL_RE.finditer(text):
        yield m.start(), "email-address"
    for m in DIGIT_RUN_RE.finditer(text):
        run = m.group()
        if PLAIN_DECIMAL_RE.fullmatch(run):
            continue
        if sum(c.isdigit() for c in run) >= 9:
            yield m.start(), "long-digit-run (phone or ID number?)"
    for m in STREET_RE.finditer(text):
        yield m.start(), "street-address"
    for m in STATE_POSTCODE_RE.finditer(text):
        yield m.start(), "street-address"
    for m in IPV4_RE.finditer(text):
        yield m.start(), "ip-address"


# --- Hidden characters ------------------------------------------------------------------
# Zero-width, bidi overrides, Unicode tags and other invisible characters can hide
# instructions from a human reviewer while the model still reads them.

INVISIBLE_LETTERS = {0x115F, 0x1160, 0x2800, 0x3164, 0xFFA0}


def _is_hidden(ch: str) -> bool:
    if ch in "\n\t":
        return False
    cp = ord(ch)
    if cp in INVISIBLE_LETTERS:
        return True
    if 0xFE00 <= cp <= 0xFE0F or 0xE0100 <= cp <= 0xE01EF:  # variation selectors
        return True
    # Cc control, Cf format (zero-width, bidi, tags, BOM), Co/Cs/Cn, Zl/Zp separators
    return unicodedata.category(ch) in {"Cc", "Cf", "Co", "Cs", "Cn", "Zl", "Zp"}


# --- Raw HTML ---------------------------------------------------------------------------

FENCE_RE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")
CODE_SPAN_RE = re.compile(r"(`+)(?:(?!\1).)+?\1")
HTML_RE = re.compile(r"<(?:[A-Za-z][A-Za-z0-9-]*|/[A-Za-z]|!--|![A-Za-z]|\?)")


def _html_findings(lines: list[str]) -> Iterable[int]:
    """Yield 1-based line numbers with raw HTML (or autolinks) outside code."""
    fence: str | None = None
    for i, line in enumerate(lines, start=1):
        m = FENCE_RE.match(line)
        if fence is None and m:
            fence = m.group(1)[0] * 3
            continue
        if fence is not None:
            if line.strip().startswith(fence):
                fence = None
            continue
        if HTML_RE.search(CODE_SPAN_RE.sub("", line)):
            yield i


# --- Denylist ---------------------------------------------------------------------------


def load_denylist(path: Path) -> list[tuple[int, re.Pattern[str]]]:
    """Return (line number in the denylist file, pattern) for each term."""
    terms: list[tuple[int, re.Pattern[str]]] = []
    for n, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        term = unicodedata.normalize("NFKC", raw).strip().casefold()
        if not term or term.startswith("#"):
            continue
        body = r"\s+".join(re.escape(part) for part in term.split())
        prefix = r"(?<!\w)" if term[0].isalnum() or term[0] == "_" else ""
        suffix = r"(?!\w)" if term[-1].isalnum() or term[-1] == "_" else ""
        terms.append((n, re.compile(prefix + body + suffix)))
    return terms


# --- Frontmatter ------------------------------------------------------------------------


def _split_frontmatter(text: str) -> tuple[str | None, int]:
    """Return (frontmatter YAML or None, 1-based line where the body starts)."""
    lines = text.split("\n")
    if not lines or lines[0].strip() != "---":
        return None, 1
    for i in range(1, len(lines)):
        if lines[i].strip() == "---":
            return "\n".join(lines[1:i]), i + 2
    return None, 1


def _project_findings(rel: str, slug: str, text: str, kb: Path) -> list[Finding]:
    out: list[Finding] = []

    def bad(detail: str) -> None:
        out.append(Finding(rel, 1, "frontmatter", detail))

    if not SLUG_RE.fullmatch(slug):
        bad("file name must be a slug: lowercase letters, digits and single hyphens")
    fm, _ = _split_frontmatter(text)
    if fm is None:
        bad("missing frontmatter block")
        return out
    try:
        data = yaml.safe_load(fm)
    except yaml.YAMLError as exc:
        bad(f"invalid YAML: {type(exc).__name__}")
        return out
    if not isinstance(data, dict):
        bad("frontmatter must be a mapping")
        return out

    for key in sorted(PROJECT_KEYS - data.keys()):
        bad(f"missing key: {key}")
    for key in sorted(map(str, data.keys() - PROJECT_KEYS - OPTIONAL_PROJECT_KEYS)):
        bad(f"unknown key: {key}")
    for key in ("title", "tagline", "summary", "status"):
        if key in data and not (isinstance(data[key], str) and data[key].strip()):
            bad(f"{key} must be a non-empty string")
    tagline = data.get("tagline")
    if isinstance(tagline, str) and len(tagline) > MAX_TAGLINE_CHARS:
        bad(f"tagline must be at most {MAX_TAGLINE_CHARS} characters")
    if "highlights" in data:
        out.extend(_highlight_findings(rel, data["highlights"]))
    if "stack" in data:
        stack = data["stack"]
        if not (
            isinstance(stack, list)
            and stack
            and all(isinstance(s, str) and s.strip() for s in stack)
        ):
            bad("stack must be a non-empty list of strings")
        elif any(s.count("(") != s.count(")") for s in stack):
            # `[AWS (S3, EC2)]` is three YAML items; quote it: `["AWS (S3, EC2)"]`.
            bad("stack item with unbalanced parentheses: quote items that contain commas")
    if "featured" in data and not isinstance(data["featured"], bool):
        bad("featured must be true or false")
    if "links" in data:
        links = data["links"]
        if not isinstance(links, dict):
            bad("links must be a mapping (use {} for none)")
        else:
            for key, url in links.items():
                if key not in LINK_KEYS:
                    bad(f"unknown link key: {key}")
                if not (isinstance(url, str) and LINK_RE.fullmatch(url)):
                    bad(f"link {key} must be an https:// URL or a site path starting with /")
    if "snapshots" in data:
        out.extend(_snapshot_entry_findings(rel, data["snapshots"], kb / SNAPSHOT_DIR / slug))
    return out


def _highlight_findings(rel: str, highlights: object) -> list[Finding]:
    """Exactly three {value, label} pairs of short text, shown large on the project page."""
    out: list[Finding] = []

    def bad(detail: str) -> None:
        out.append(Finding(rel, 1, "frontmatter", detail))

    if not (isinstance(highlights, list) and len(highlights) == HIGHLIGHT_COUNT):
        bad(f"highlights must be a list of exactly {HIGHLIGHT_COUNT}")
        return out
    limits = {"value": MAX_HIGHLIGHT_VALUE_CHARS, "label": MAX_HIGHLIGHT_LABEL_CHARS}
    for n, entry in enumerate(highlights, start=1):
        if not (isinstance(entry, dict) and set(entry) == set(limits)):
            bad(f"highlight {n} must have exactly: value, label")
            continue
        for key, limit in limits.items():
            text = entry[key]
            # `value: 49` is a YAML number: quote it, so it is shown as written.
            if not (isinstance(text, str) and text.strip() and len(text) <= limit):
                bad(f"highlight {n} {key} must be quoted text of at most {limit} characters")
    return out


def _snapshot_entry_findings(rel: str, snapshots: object, folder: Path) -> list[Finding]:
    """Each entry is {file, alt}; the file must exist in knowledge/snapshots/<slug>/."""
    out: list[Finding] = []

    def bad(detail: str) -> None:
        out.append(Finding(rel, 1, "frontmatter", detail))

    if not (isinstance(snapshots, list) and snapshots):
        bad("snapshots must be a non-empty list (or leave the key out)")
        return out
    for n, entry in enumerate(snapshots, start=1):
        if not (isinstance(entry, dict) and set(entry) == {"file", "alt"}):
            bad(f"snapshot {n} must have exactly: file, alt")
            continue
        file, alt = entry["file"], entry["alt"]
        if not (isinstance(file, str) and SNAPSHOT_FILE_RE.fullmatch(file)):
            bad(f"snapshot {n} file must be a plain lowercase file name (png, jpg, webp, svg)")
        elif not (folder / file).is_file():
            bad(f"snapshot {n} file not found in {SNAPSHOT_DIR}/{folder.name}/")
        if not (isinstance(alt, str) and alt.strip() and len(alt) <= MAX_ALT_CHARS):
            bad(f"snapshot {n} alt must be non-empty text of at most {MAX_ALT_CHARS} characters")
    return out


# --- Snapshot images --------------------------------------------------------------------

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
PNG_METADATA_CHUNKS = {b"tEXt", b"zTXt", b"iTXt", b"eXIf"}
JPEG_METADATA_MARKERS = {0xE1: "EXIF/XMP", 0xED: "IPTC", 0xFE: "comment"}
WEBP_METADATA_CHUNKS = {b"EXIF", b"XMP "}
SVG_FORBIDDEN = [
    (re.compile(r"<\s*script", re.I), "script element"),
    (re.compile(r"<\s*foreignObject", re.I), "foreignObject element"),
    (re.compile(r"<!\s*(?:DOCTYPE|ENTITY)", re.I), "DOCTYPE or ENTITY declaration"),
    (re.compile(r"\son[a-z]+\s*=", re.I), "event-handler attribute"),
    (re.compile(r"""href\s*=\s*["'](?!#)""", re.I), "link to anything but an internal #id"),
    (re.compile(r"""url\(\s*["']?(?!#)""", re.I), "url() to anything but an internal #id"),
    (re.compile(r"@import", re.I), "CSS @import"),
]


def _png_metadata(data: bytes) -> list[str]:
    if not data.startswith(PNG_SIGNATURE):
        return ["not a valid PNG"]
    found, pos = [], len(PNG_SIGNATURE)
    while pos + 8 <= len(data):
        length = int.from_bytes(data[pos : pos + 4], "big")
        kind = data[pos + 4 : pos + 8]
        if kind in PNG_METADATA_CHUNKS:
            found.append(f"{kind.decode()} chunk")
        if kind == b"IEND":
            break
        pos += 12 + length
    return found


def _jpeg_metadata(data: bytes) -> list[str]:
    if not data.startswith(b"\xff\xd8"):
        return ["not a valid JPEG"]
    found, pos = [], 2
    while pos + 4 <= len(data) and data[pos] == 0xFF:
        marker = data[pos + 1]
        if marker == 0xDA:  # start of scan: no more metadata segments
            break
        if marker in JPEG_METADATA_MARKERS:
            found.append(f"{JPEG_METADATA_MARKERS[marker]} segment")
        pos += 2 + int.from_bytes(data[pos + 2 : pos + 4], "big")
    return found


def _webp_metadata(data: bytes) -> list[str]:
    if not (data[:4] == b"RIFF" and data[8:12] == b"WEBP"):
        return ["not a valid WebP"]
    found, pos = [], 12
    while pos + 8 <= len(data):
        kind = data[pos : pos + 4]
        size = int.from_bytes(data[pos + 4 : pos + 8], "little")
        if kind in WEBP_METADATA_CHUNKS:
            found.append(f"{kind.decode().strip()} chunk")
        pos += 8 + size + (size & 1)
    return found


def _image_findings(
    path: Path, rel: str, denylist: list[tuple[int, re.Pattern[str]]]
) -> list[Finding]:
    ext = path.suffix.lower()
    if ext not in IMAGE_EXTS:
        return [Finding(rel, 1, "snapshot-type", "only png, jpg, webp and svg are allowed")]
    data = path.read_bytes()
    out: list[Finding] = []
    if len(data) > MAX_IMAGE_BYTES:
        out.append(Finding(rel, 1, "snapshot-size", "over 1 MiB; resize or compress it"))
    if ext == ".svg":
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            return [*out, Finding(rel, 1, "encoding", "file must be UTF-8")]
        out.extend(_text_findings(rel, text, denylist))
        for pattern, what in SVG_FORBIDDEN:
            for m in pattern.finditer(text):
                out.append(Finding(rel, text.count("\n", 0, m.start()) + 1, "svg-unsafe", what))
        return out
    reader = {".png": _png_metadata, ".webp": _webp_metadata}.get(ext, _jpeg_metadata)
    for what in reader(data):
        out.append(Finding(rel, 1, "image-metadata", f"{what}; run tools/clean_image.py"))
    return out


# --- Driver -----------------------------------------------------------------------------


def _text_findings(
    rel: str, raw: str, denylist: list[tuple[int, re.Pattern[str]]]
) -> list[Finding]:
    """Hidden characters, personal-data patterns and denylist terms in any text file."""
    findings: list[Finding] = []
    for i, line in enumerate(raw.split("\n"), start=1):
        if any(_is_hidden(ch) for ch in line):
            findings.append(Finding(rel, i, "hidden-character"))

    # Normalise for matching. Newlines survive NFKC and casefold, so offsets map to lines.
    norm = unicodedata.normalize("NFKC", raw)

    def line_of(text: str, offset: int) -> int:
        return text.count("\n", 0, offset) + 1

    for offset, rule in _pii_findings(norm):
        findings.append(Finding(rel, line_of(norm, offset), rule))

    folded = norm.casefold()
    for term_no, pattern in denylist:
        for m in pattern.finditer(folded):
            findings.append(
                Finding(rel, line_of(folded, m.start()), "private-term", f"denylist line {term_no}")
            )
    return findings


def lint_file(path: Path, kb: Path, denylist: list[tuple[int, re.Pattern[str]]]) -> list[Finding]:
    rel = path.relative_to(kb.parent).as_posix()
    if path.relative_to(kb).parts[0] == SNAPSHOT_DIR:
        return sorted(set(_image_findings(path, rel, denylist)))
    if path.suffix != ".md":
        return [Finding(rel, 1, "file-type", "only Markdown here; images go in snapshots/")]
    try:
        raw = path.read_bytes().decode("utf-8")
    except UnicodeDecodeError:
        return [Finding(rel, 1, "encoding", "file must be UTF-8")]

    findings = _text_findings(rel, raw, denylist)
    for i in _html_findings(raw.split("\n")):
        findings.append(Finding(rel, i, "raw-html", "use Markdown, not HTML or <autolinks>"))
    if path.parent == kb / "projects":
        findings.extend(_project_findings(rel, path.stem, raw, kb))
    return sorted(set(findings))


def iter_kb_files(kb: Path) -> list[Path]:
    """Every file under knowledge/ except generated output and OS clutter."""
    return sorted(
        p
        for p in kb.rglob("*")
        if p.is_file()
        and p.name != ".DS_Store"
        and not (set(p.relative_to(kb).parts[:-1]) & SKIP_DIRS)
    )


def lint(kb: Path, denylist: list[tuple[int, re.Pattern[str]]]) -> tuple[int, list[Finding]]:
    files = iter_kb_files(kb)
    findings: list[Finding] = []
    for path in files:
        findings.extend(lint_file(path, kb, denylist))
    return len(files), findings


def resolve_denylist(arg: str | None) -> Path | None:
    if arg:
        return Path(arg)
    if env := os.environ.get(DENYLIST_ENV):
        return Path(env)
    return DEFAULT_DENYLIST if DEFAULT_DENYLIST.exists() else None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--kb", default=str(DEFAULT_KB), help="knowledge directory")
    parser.add_argument("--denylist", help=f"private terms file (or ${DENYLIST_ENV})")
    parser.add_argument(
        "--require-denylist",
        action="store_true",
        help="fail if no denylist is found or it has no terms (use in CI)",
    )
    args = parser.parse_args(argv)

    kb = Path(args.kb).resolve()
    if not kb.is_dir():
        print(f"kb_lint: not a directory: {kb}", file=sys.stderr)
        return 2

    denylist_path = resolve_denylist(args.denylist)
    denylist: list[tuple[int, re.Pattern[str]]] = []
    if denylist_path is None:
        msg = "no private_terms.txt found; denylist check skipped"
        if args.require_denylist:
            print(f"kb_lint: {msg}", file=sys.stderr)
            return 2
        print(f"kb_lint: warning: {msg}", file=sys.stderr)
    elif not denylist_path.is_file():
        print(f"kb_lint: denylist not found: {denylist_path}", file=sys.stderr)
        return 2
    else:
        denylist = load_denylist(denylist_path)
        if not denylist and args.require_denylist:
            print("kb_lint: denylist has no terms", file=sys.stderr)
            return 2

    n_files, findings = lint(kb, denylist)
    for f in findings:
        print(f)
    print(
        f"kb_lint: {n_files} files, {len(denylist)} denylist terms, {len(findings)} findings",
        file=sys.stderr,
    )
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
