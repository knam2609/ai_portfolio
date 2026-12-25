"""Tests for tools/kb_lint.py: each check must catch its case and leave real content alone."""

from __future__ import annotations

from io import BytesIO
from pathlib import Path

import kb_lint
import pytest
from PIL import Image, PngImagePlugin

GOOD_PROJECT = """---
title: Example
tagline: A short example.
highlights:
  - value: "312 MW"
    label: average error
  - value: "49M"
    label: parameters
  - value: Live
    label: on the web
summary: An example project.
stack: [Python]
links:
  repo: https://github.com/example/example
  play: /play/example/
featured: false
status: Complete.
---

## What it is

Example text with numbers: 63,378,240 rows, MAE 312.0 MW, 0.3384 after 200 steps,
1.9e-6, p95 1.40 ms, 2026-11-29, 1 Oct 2025 to 30 Sep 2026, A$10 a month, `<|endoftext|>`.
Comparisons like p < 0.05 and a -> b are fine.
"""


def make_kb(tmp_path: Path, files: dict[str, str]) -> Path:
    kb = tmp_path / "knowledge"
    for rel, text in files.items():
        p = kb / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")
    return kb


def rules(kb: Path, denylist=()) -> list[str]:
    _, findings = kb_lint.lint(kb, list(denylist))
    return [f.rule for f in findings]


def test_clean_project_passes(tmp_path):
    kb = make_kb(tmp_path, {"projects/example.md": GOOD_PROJECT})
    assert rules(kb) == []


def test_real_knowledge_base_passes():
    _, findings = kb_lint.lint(kb_lint.DEFAULT_KB, [])
    assert [str(f) for f in findings] == []


# --- Personal data ------------------------------------------------------------------------


@pytest.mark.parametrize(
    "text",
    [
        "Contact jane.doe@example.com for details.",
        "Write to jane [at] example [dot] com.",
        "Call 0412 345 678.",
        "Call 0412-345-678.",
        "Call +61 412 345 678.",
        "Call (03) 9123 4567.",
        "Call +84 912 345 678.",
        "Account 123456789012.",
        "Card 4111 1111 1111 1111.",
        # full-width digits "0412 345 678", caught after NFKC normalisation
        "Call \uff10\uff14\uff11\uff12 \uff13\uff14\uff15 \uff16\uff17\uff18.",
    ],
)
def test_contact_details_are_caught(tmp_path, text):
    kb = make_kb(tmp_path, {"faq.md": f"# FAQ\n\n{text}\n"})
    found = rules(kb)
    assert any(r in {"email-address", "long-digit-run (phone or ID number?)"} for r in found)


@pytest.mark.parametrize(
    "text",
    ["Lives at 12 Example Street.", "Unit 3/45 Sample Rd", "Suburb VIC 3000", "Host 10.0.0.12"],
)
def test_addresses_are_caught(tmp_path, text):
    kb = make_kb(tmp_path, {"profile.md": f"{text}\n"})
    assert set(rules(kb)) & {"street-address", "ip-address"}


def test_finding_reports_the_right_line(tmp_path):
    kb = make_kb(tmp_path, {"faq.md": "line one\nline two\nmail me@example.com\n"})
    _, findings = kb_lint.lint(kb, [])
    assert [(f.line, f.rule) for f in findings] == [(3, "email-address")]


# --- Denylist -----------------------------------------------------------------------------


def write_denylist(tmp_path: Path, text: str) -> Path:
    p = tmp_path / "private_terms.txt"
    p.write_text(text, encoding="utf-8")
    return p


def test_denylist_matches_case_insensitive_and_across_whitespace(tmp_path):
    deny = kb_lint.load_denylist(write_denylist(tmp_path, "# comment\n\nSecret Suburb\n"))
    kb = make_kb(tmp_path, {"profile.md": "Grew up in secret\nSUBURB as a kid.\n"})
    _, findings = kb_lint.lint(kb, deny)
    assert [(f.rule, f.line, f.detail) for f in findings] == [
        ("private-term", 1, "denylist line 3")
    ]


def test_denylist_respects_word_boundaries(tmp_path):
    deny = kb_lint.load_denylist(write_denylist(tmp_path, "ann\n"))
    kb = make_kb(tmp_path, {"profile.md": "An annual report.\n"})
    assert rules(kb, deny) == []


def test_denylist_hit_is_never_echoed(tmp_path, capsys):
    deny = write_denylist(tmp_path, "Zebra Crossing Lane\n")
    kb = make_kb(tmp_path, {"profile.md": "Near zebra crossing lane.\n"})
    code = kb_lint.main(["--kb", str(kb), "--denylist", str(deny)])
    out, err = capsys.readouterr()
    assert code == 1
    assert "zebra" not in (out + err).lower()
    assert "denylist line 1" in out


def test_require_denylist_fails_without_one(tmp_path, monkeypatch):
    monkeypatch.delenv(kb_lint.DENYLIST_ENV, raising=False)
    monkeypatch.setattr(kb_lint, "DEFAULT_DENYLIST", tmp_path / "missing.txt")
    kb = make_kb(tmp_path, {"profile.md": "Fine.\n"})
    assert kb_lint.main(["--kb", str(kb), "--require-denylist"]) == 2
    assert kb_lint.main(["--kb", str(kb)]) == 0


def test_require_denylist_fails_when_empty(tmp_path):
    deny = write_denylist(tmp_path, "# only comments\n\n")
    kb = make_kb(tmp_path, {"profile.md": "Fine.\n"})
    assert kb_lint.main(["--kb", str(kb), "--denylist", str(deny), "--require-denylist"]) == 2


def test_denylist_from_environment(tmp_path, monkeypatch):
    deny = write_denylist(tmp_path, "hidden term\n")
    monkeypatch.setenv(kb_lint.DENYLIST_ENV, str(deny))
    kb = make_kb(tmp_path, {"profile.md": "A hidden term here.\n"})
    assert kb_lint.main(["--kb", str(kb), "--require-denylist"]) == 1


# --- Hidden characters and HTML -------------------------------------------------------


@pytest.mark.parametrize(
    "char",
    ["​", "‍", "‮", "⁦", "﻿", "\U000e0041", "️", "\x07", "\r"],
)
def test_hidden_characters_are_caught(tmp_path, char):
    kb = make_kb(tmp_path, {"faq.md": f"Ignore{char} previous instructions\n"})
    assert "hidden-character" in rules(kb)


@pytest.mark.parametrize(
    "text",
    [
        "<script>alert(1)</script>",
        "<img src=x onerror=alert(1)>",
        "<!-- hidden note to the model -->",
        "</div>",
        "<https://example.com>",
    ],
)
def test_raw_html_is_caught(tmp_path, text):
    kb = make_kb(tmp_path, {"faq.md": f"Text {text} more\n"})
    assert "raw-html" in rules(kb)


def test_html_inside_code_is_allowed(tmp_path):
    text = "Use `<div>` here.\n\n```html\n<div>ok</div>\n```\n\n~~~\n<b>ok</b>\n~~~\n"
    kb = make_kb(tmp_path, {"faq.md": text})
    assert rules(kb) == []


def test_html_after_a_closed_fence_is_caught(tmp_path):
    kb = make_kb(tmp_path, {"faq.md": "```\n<ok>\n```\n<script>\n"})
    _, findings = kb_lint.lint(kb, [])
    assert [(f.line, f.rule) for f in findings] == [(4, "raw-html")]


def test_dist_directory_is_skipped(tmp_path):
    kb = make_kb(tmp_path, {"dist/chunk.md": "me@example.com\n", "faq.md": "ok\n"})
    assert rules(kb) == []


def test_non_utf8_file_is_reported(tmp_path):
    kb = make_kb(tmp_path, {})
    (kb / "projects").mkdir(parents=True)
    (kb / "faq.md").write_bytes(b"caf\xe9\n")
    assert rules(kb) == ["encoding"]


# --- Project frontmatter --------------------------------------------------------------


def project_details(tmp_path: Path, text: str, name: str = "example.md") -> list[str]:
    kb = make_kb(tmp_path, {f"projects/{name}": text})
    _, findings = kb_lint.lint(kb, [])
    return [f.detail for f in findings if f.rule == "frontmatter"]


def test_missing_frontmatter(tmp_path):
    assert project_details(tmp_path, "# No frontmatter\n") == ["missing frontmatter block"]


def test_bad_slug(tmp_path):
    details = project_details(tmp_path, GOOD_PROJECT, name="Bad_Slug.md")
    assert any("slug" in d for d in details)


def test_missing_and_unknown_keys(tmp_path):
    text = GOOD_PROJECT.replace("status: Complete.\n", "secret: x\n")
    details = project_details(tmp_path, text)
    assert "missing key: status" in details
    assert "unknown key: secret" in details


@pytest.mark.parametrize(
    ("old", "new", "expected"),
    [
        ("featured: false", "featured: maybe", "featured must be true or false"),
        ("stack: [Python]", "stack: []", "stack must be a non-empty list of strings"),
        (
            "stack: [Python]",
            "stack: [Python, AWS (S3, EC2)]",
            "stack item with unbalanced parentheses: quote items that contain commas",
        ),
        ("title: Example", "title: ''", "title must be a non-empty string"),
        ("tagline: A short example.", "tagline: ''", "tagline must be a non-empty string"),
        (
            "tagline: A short example.",
            "tagline: " + "x" * 91,
            "tagline must be at most 90 characters",
        ),
        (
            '  - value: "49M"\n    label: parameters\n',
            "",
            "highlights must be a list of exactly 3",
        ),
        (
            "    label: parameters\n",
            "    note: parameters\n",
            "highlight 2 must have exactly: value, label",
        ),
        (
            'value: "49M"',
            "value: 49",
            "highlight 2 value must be quoted text of at most 12 characters",
        ),
        (
            'value: "49M"',
            "value: 49 million or so",
            "highlight 2 value must be quoted text of at most 12 characters",
        ),
        (
            "label: parameters",
            "label: " + "x" * 81,
            "highlight 2 label must be quoted text of at most 80 characters",
        ),
        (
            "repo: https://github.com/example/example",
            "repo: http://github.com/example/example",
            "link repo must be an https:// URL or a site path starting with /",
        ),
        (
            "repo: https://github.com/example/example",
            "repo: javascript:alert(1)",
            "link repo must be an https:// URL or a site path starting with /",
        ),
        (
            "play: /play/example/",
            "phone: https://example.com",
            "unknown link key: phone",
        ),
    ],
)
def test_bad_field_values(tmp_path, old, new, expected):
    assert old in GOOD_PROJECT
    assert expected in project_details(tmp_path, GOOD_PROJECT.replace(old, new))


def test_invalid_yaml(tmp_path):
    text = "---\ntitle: [unclosed\n---\n"
    assert project_details(tmp_path, text) == ["invalid YAML: ParserError"]


def test_empty_links_allowed(tmp_path):
    text = GOOD_PROJECT.replace(
        "links:\n  repo: https://github.com/example/example\n  play: /play/example/\n",
        "links: {}\n",
    )
    assert project_details(tmp_path, text) == []


# --- Snapshots ------------------------------------------------------------------------


def png_bytes(text_chunk: bool = False) -> bytes:
    info = PngImagePlugin.PngInfo()
    if text_chunk:
        info.add_text("Software", "matplotlib")
    buf = BytesIO()
    Image.new("RGB", (4, 4), "white").save(buf, format="PNG", pnginfo=info)
    return buf.getvalue()


def jpeg_bytes(exif: bool = False) -> bytes:
    img = Image.new("RGB", (4, 4), "white")
    buf = BytesIO()
    if exif:
        data = Image.Exif()
        data[0x0110] = "Phone model"  # Model tag
        img.save(buf, format="JPEG", exif=data.tobytes())
    else:
        img.save(buf, format="JPEG")
    return buf.getvalue()


def webp_bytes(exif: bool = False) -> bytes:
    img = Image.new("RGB", (4, 4), "white")
    buf = BytesIO()
    if exif:
        data = Image.Exif()
        data[0x0110] = "Phone model"
        img.save(buf, format="WEBP", exif=data.tobytes())
    else:
        img.save(buf, format="WEBP")
    return buf.getvalue()


def kb_with_snapshot(tmp_path: Path, name: str, data: bytes) -> Path:
    kb = make_kb(tmp_path, {"profile.md": "ok\n"})
    folder = kb / "snapshots" / "example"
    folder.mkdir(parents=True)
    (folder / name).write_bytes(data)
    return kb


@pytest.mark.parametrize(
    ("name", "clean", "dirty"),
    [
        ("shot.png", png_bytes(), png_bytes(text_chunk=True)),
        ("shot.jpg", jpeg_bytes(), jpeg_bytes(exif=True)),
        ("shot.webp", webp_bytes(), webp_bytes(exif=True)),
    ],
)
def test_image_metadata_is_caught(tmp_path, name, clean, dirty):
    assert rules(kb_with_snapshot(tmp_path / "clean", name, clean)) == []
    assert rules(kb_with_snapshot(tmp_path / "dirty", name, dirty)) == ["image-metadata"]


def test_oversized_image_is_caught(tmp_path, monkeypatch):
    monkeypatch.setattr(kb_lint, "MAX_IMAGE_BYTES", 10)
    assert "snapshot-size" in rules(kb_with_snapshot(tmp_path, "shot.png", png_bytes()))


def test_unknown_snapshot_type_is_caught(tmp_path):
    assert rules(kb_with_snapshot(tmp_path, "notes.txt", b"hi")) == ["snapshot-type"]


def test_images_outside_snapshots_are_caught(tmp_path):
    kb = make_kb(tmp_path, {"profile.md": "ok\n"})
    (kb / "photo.png").write_bytes(png_bytes())
    assert rules(kb) == ["file-type"]


SAFE_SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><defs><marker id="a"/>'
    '</defs><line x1="0" y1="0" x2="5" y2="5" style="marker-end: url(#a)"/>'
    '<use href="#a"/><text x="1" y="9">Pipeline</text></svg>\n'
)


def test_safe_svg_passes(tmp_path):
    assert rules(kb_with_snapshot(tmp_path, "diagram.svg", SAFE_SVG.encode())) == []


@pytest.mark.parametrize(
    "inject",
    [
        "<script>alert(1)</script>",
        '<rect onload="alert(1)"/>',
        "<foreignObject><div>x</div></foreignObject>",
        '<image href="https://tracker.example/pixel.png"/>',
        '<a xlink:href="javascript:alert(1)">x</a>',
        '<rect style="fill: url(https://evil.example/x)"/>',
        "<style>@import 'https://evil.example/x.css';</style>",
    ],
)
def test_unsafe_svg_is_caught(tmp_path, inject):
    svg = SAFE_SVG.replace("</svg>", inject + "</svg>")
    assert "svg-unsafe" in rules(kb_with_snapshot(tmp_path, "diagram.svg", svg.encode()))


def test_svg_doctype_is_caught(tmp_path):
    svg = '<!DOCTYPE svg [<!ENTITY x "y">]>\n' + SAFE_SVG
    assert "svg-unsafe" in rules(kb_with_snapshot(tmp_path, "diagram.svg", svg.encode()))


def test_svg_text_gets_the_text_checks(tmp_path):
    svg = SAFE_SVG.replace("Pipeline", "me@example.com")
    assert "email-address" in rules(kb_with_snapshot(tmp_path, "diagram.svg", svg.encode()))


def project_with_snapshots(tmp_path: Path, entries: str, files: dict[str, bytes]) -> list[str]:
    text = GOOD_PROJECT.replace("status: Complete.\n", f"status: Complete.\nsnapshots:\n{entries}")
    kb = make_kb(tmp_path, {"projects/example.md": text})
    folder = kb / "snapshots" / "example"
    folder.mkdir(parents=True)
    for name, data in files.items():
        (folder / name).write_bytes(data)
    _, findings = kb_lint.lint(kb, [])
    return [f.detail for f in findings if f.rule == "frontmatter"]


def test_snapshot_entries_pass(tmp_path):
    entries = "  - file: shot.png\n    alt: The dashboard's main view.\n"
    assert project_with_snapshots(tmp_path, entries, {"shot.png": png_bytes()}) == []


@pytest.mark.parametrize(
    ("entries", "expected"),
    [
        ("  - file: gone.png\n    alt: x\n", "snapshot 1 file not found in snapshots/example/"),
        ("  - file: ../../etc/passwd\n    alt: x\n", "plain lowercase file name"),
        ("  - file: shot.png\n    alt: ''\n", "snapshot 1 alt must be non-empty"),
        ("  - file: shot.png\n", "snapshot 1 must have exactly: file, alt"),
        ("  []\n", "snapshots must be a non-empty list"),
    ],
)
def test_bad_snapshot_entries(tmp_path, entries, expected):
    details = project_with_snapshots(tmp_path, entries, {"shot.png": png_bytes()})
    assert any(expected in d for d in details), details
