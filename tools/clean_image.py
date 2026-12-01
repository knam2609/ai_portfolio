"""Strip metadata from snapshot images, and optionally shrink them, in place.

EXIF, XMP, IPTC and PNG text chunks can carry GPS position, device, author and software
details. Re-encoding the pixels with Pillow and nothing else drops all of them.
tools/kb_lint.py rejects any snapshot that still has metadata.

Usage:
    uv run python tools/clean_image.py [--max-width 1600] FILE [FILE ...]
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from PIL import Image

FORMATS = {".png": "PNG", ".jpg": "JPEG", ".jpeg": "JPEG", ".webp": "WEBP"}


def clean(path: Path, max_width: int | None) -> tuple[int, int]:
    """Rewrite one image without metadata; return (bytes before, bytes after)."""
    fmt = FORMATS.get(path.suffix.lower())
    if fmt is None:
        raise ValueError(f"unsupported file type: {path.name}")
    before = path.stat().st_size
    with Image.open(path) as img:
        img.load()
        pixels = img.copy()  # a copy carries no info/exif from the source file
    pixels.info = {}
    if max_width and pixels.width > max_width:
        height = round(pixels.height * max_width / pixels.width)
        pixels = pixels.resize((max_width, height), Image.Resampling.LANCZOS)
    if fmt == "JPEG" and pixels.mode not in {"RGB", "L"}:
        pixels = pixels.convert("RGB")
    options = {"PNG": {"optimize": True}, "JPEG": {"quality": 88}, "WEBP": {"quality": 85}}[fmt]
    pixels.save(path, format=fmt, **options)
    return before, path.stat().st_size


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("files", nargs="+", type=Path)
    parser.add_argument("--max-width", type=int, default=None, help="downscale wider images")
    args = parser.parse_args(argv)
    for path in args.files:
        before, after = clean(path, args.max_width)
        print(f"{path}: {before:,} -> {after:,} bytes, metadata removed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
