"""tools/build_demo_data.py: only the published sources, read at the right times."""

from __future__ import annotations

import datetime as dt
import hashlib
import json
import math
import zipfile

import build_demo_data as demo
import pytest

DAYS = {
    "median-error day": "2026-04-11",
    "seeded draw": "2025-10-19",
    "largest severe event": "2026-07-08",
    "highest-error day": "2026-08-09",
}


def iso(time: dt.datetime) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ")


def snapshot(tmp_path, *, drop_interval=False):
    """A snapshot whose values are their own times: minutes since the forecast's midnight."""
    windows = [{"day": "2024-12-16", "label": "highest-error day", "rule": 1, "split": "dev"}]
    replies = {}
    for label, day in DAYS.items():
        windows.append({"day": day, "label": label, "rule": 2, "split": "holdout"})
        midnight = dt.datetime.fromisoformat(day) - dt.timedelta(hours=10)
        for offset in (-1, 0):
            start = midnight + dt.timedelta(days=offset)
            rows = [
                {
                    "interval_end": iso(start + dt.timedelta(minutes=m)),
                    "demand_mw": offset * 1440 + m + 0.4,
                }
                for m in range(5, 1445, 5)
            ]
            if drop_interval and offset == 0:
                del rows[100]
            end = iso(start + dt.timedelta(days=1))
            replies[f"/v1/actuals?end={end}&start={iso(start)}"] = {"intervals": rows}
        replies[f"/v1/forecasts/demand?issue_time={iso(midnight)}"] = {
            "split": "holdout",
            "unit": "MW",
            "leads": [
                {
                    "target_end": iso(midnight + dt.timedelta(minutes=m)),
                    "point_mw": 10_000 + m,
                    "lo80_mw": 9_000 + m,
                    "hi80_mw": 11_000 + m,
                }
                for m in range(5, 1445, 5)
            ],
        }
    path = tmp_path / "snapshot.zip"
    with zipfile.ZipFile(path, "w") as archive:
        requests = {}
        for i, (request, reply) in enumerate(replies.items()):
            requests[request] = {"member": f"r/{i}.json"}
            archive.writestr(f"r/{i}.json", json.dumps(reply))
        manifest = {"info": {"windows": windows}, "requests": requests}
        archive.writestr("manifest.json", json.dumps(manifest))
    return path, hashlib.sha256(path.read_bytes()).hexdigest()


def test_gridcast_takes_the_holdout_days_at_the_right_half_hours(tmp_path):
    path, sha = snapshot(tmp_path)
    days = demo.gridcast(path, sha)["days"]
    assert {name: day["date"] for name, day in days.items()} == {
        "typical": "2026-04-11",
        "random": "2025-10-19",
        "spike": "2026-07-08",
        "worst": "2026-08-09",
    }
    half_hours = list(range(30, 1441, 30))
    for day in days.values():
        assert day["actual"] == half_hours
        assert day["before"] == [m - 1440 for m in half_hours]
        assert day["model"] == [10_000 + m for m in half_hours]
        assert day["low"] == [9_000 + m for m in half_hours]
        assert day["high"] == [11_000 + m for m in half_hours]


def test_gridcast_refuses_another_file_or_a_day_with_a_gap(tmp_path):
    path, _ = snapshot(tmp_path)
    with pytest.raises(demo.DemoDataError, match="SHA-256"):
        demo.gridcast(path)
    path, sha = snapshot(tmp_path, drop_interval=True)
    with pytest.raises(demo.DemoDataError, match="full intervals"):
        demo.gridcast(path, sha)


def reports(tmp_path, *, fingerprint="same"):
    base = {
        "eval": {"eval_config_fingerprint": "same", "split": "val"},
        "metrics": {demo.PERSONAL: {"mean": 7.0, "n": 4}, demo.GENERAL: {"mean": 3.0, "n": 4}},
    }
    change = {
        str(share): {
            demo.PERSONAL: {"changes": [0] * 4, "mean": -share / 50},
            demo.GENERAL: {"changes": [0] * 4, "mean": share / 100},
        }
        for share in demo.CHAT_SHARES
    }
    study = {
        "eval": {"eval_config_fingerprint": fingerprint, "split": "val"},
        "n_bases": 4,
        "from_base": change,
    }
    for name, data in (("noise_floor/p1-eval", base), ("e1/paired", study)):
        file = tmp_path / "reports" / f"{name}.json"
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(json.dumps(data), "utf-8")
    return tmp_path


def test_minime_gives_each_mix_as_perplexity(tmp_path):
    data = demo.minime(reports(tmp_path))
    assert data["runs"] == 4
    assert [mix["chat"] for mix in data["mixes"]] == [0, 25, 50, 100]
    assert data["mixes"][0] == {
        "chat": 0,
        "voice": round(math.exp(7), 1),
        "general": round(math.exp(3), 1),
    }
    assert data["mixes"][3]["voice"] == round(math.exp(5), 1)
    assert data["mixes"][3]["general"] == round(math.exp(4), 1)


def test_minime_refuses_scores_from_different_evaluations(tmp_path):
    with pytest.raises(demo.DemoDataError, match="scored differently"):
        demo.minime(reports(tmp_path, fingerprint="other"))


def edger_report(tmp_path, *, model=demo.EDGER_MODEL, old=0.25, **matchup):
    record = {"games": 40, "wins": 30, "losses": 10, "draws": 0} | matchup
    report = {
        "promoted_model_id": model,
        "matchups": {"heuristic": record},
        "gates": {"frozen_league": {"champion_reference_mean": old}},
    }
    file = tmp_path / demo.EDGER_REPORT
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(json.dumps(report), "utf-8")
    return tmp_path


def test_edge_royale_counts_wins_for_both_models(tmp_path):
    data = demo.edge_royale(edger_report(tmp_path))
    assert data["games"] == 40
    assert data["wins"] == {"old": 10, "new": 30}


@pytest.mark.parametrize(
    ("change", "message"),
    [
        ({"model": "edger_v3"}, "promoted model is edger_v3"),
        ({"wins": 29, "draws": 1}, "not all wins and losses"),
        ({"losses": 9}, "not all wins and losses"),
        ({"old": 0.26}, "whole number of wins"),
    ],
)
def test_edge_royale_refuses_a_report_the_squares_cannot_show(tmp_path, change, message):
    with pytest.raises(demo.DemoDataError, match=message):
        demo.edge_royale(edger_report(tmp_path, **change))


def test_the_site_ships_the_edger_scores_its_page_states():
    data = json.loads((demo.DEFAULT_OUT / "edge-royale-demo.json").read_text("utf-8"))
    page = (demo.REPO / "knowledge/projects/edge-royale.md").read_text("utf-8")
    new, old = (data["wins"][model] / data["games"] for model in ("new", "old"))
    assert f"heuristic bot: {new:.3f}, where the previous Edger scored {old:.3f}" in page


def test_main_writes_readable_json_and_reports_bad_input(tmp_path, capsys):
    out = tmp_path / "data"
    repo = str(reports(tmp_path))
    assert demo.main(["--minime", repo, "--out", str(out)]) == 0
    text = (out / "minime-demo.json").read_text("utf-8")
    assert json.loads(text) == demo.minime(tmp_path)
    assert max(len(line) for line in text.splitlines()) < 120

    assert demo.main(["--gridcast", str(tmp_path / "none.zip"), "--out", str(out)]) == 2
    assert "none.zip" in capsys.readouterr().err
    assert not (out / "gridcast-demo.json").exists()


def test_the_site_ships_what_the_published_snapshot_holds():
    """The checked-in data names the pinned snapshot, and each day is complete."""
    data = json.loads((demo.DEFAULT_OUT / "gridcast-demo.json").read_text("utf-8"))
    assert data["source"] == {"url": demo.SNAPSHOT_URL, "sha256": demo.SNAPSHOT_SHA256}
    for day in data["days"].values():
        assert {len(day[k]) for k in ("before", "actual", "model", "low", "high")} == {48}
