"""tools/clean_image.py must leave images that kb_lint accepts."""

from __future__ import annotations

import clean_image
import kb_lint
from PIL import Image, PngImagePlugin


def test_clean_removes_metadata_and_resizes(tmp_path):
    kb = tmp_path / "knowledge"
    folder = kb / "snapshots" / "example"
    folder.mkdir(parents=True)

    png = folder / "chart.png"
    info = PngImagePlugin.PngInfo()
    info.add_text("Author", "someone")
    Image.new("RGB", (40, 20), "white").save(png, pnginfo=info)

    jpg = folder / "photo.jpg"
    exif = Image.Exif()
    exif[0x0110] = "Phone model"
    Image.new("RGB", (40, 20), "white").save(jpg, exif=exif.tobytes())

    _, before = kb_lint.lint(kb, [])
    assert sorted(f.rule for f in before) == ["image-metadata", "image-metadata"]

    assert clean_image.main(["--max-width", "20", str(png), str(jpg)]) == 0

    _, after = kb_lint.lint(kb, [])
    assert after == []
    with Image.open(png) as img:
        assert img.size == (20, 10)
