"""Build the data behind the project pages' demos (docs/PLAN.md, "Demos").

The site's CSP lets a page fetch only from the chat API, so each demo's numbers are
bundled into its script from web/src/data/. This writes those files from what the projects
themselves published, so no number on the site is typed by hand:

* GridCast-AU: the public dashboard's snapshot, a release asset of the public repository
  (URL below). Its SHA-256 must match. The demo uses the four windows from the holdout
  year, which a fixed rule picked (docs/m6_snapshot_windows.md in that repository). Each
  day has the demand of the day before, the forecast issued at midnight, and what happened,
  every half-hour in market time (UTC+10).
* MiniMe: the committed reports of the study that varied how much of the training mix was
  Nam's own chat. Loss is given as perplexity, exp(loss): how many equally likely options
  the model is torn between.
* edge_royale: the evaluation report committed with the promoted Edger. It has the new
  model's record against the rule-based bot, and the score of the model it replaced over
  the same number of games.

The VN-Index demo needs no file here: it reads the table in knowledge/projects/vn-index.md.

Usage:
    uv run python tools/build_demo_data.py [--gridcast SNAPSHOT.zip] [--minime REPO_DIR]
                                           [--edge-royale REPO_DIR] [--out DIR]

Exit codes: 0 written, 2 the input is missing, changed or not what the demo expects.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import math
import sys
import zipfile
from collections.abc import Sequence
from pathlib import Path
from typing import Any

REPO = Path(__file__).resolve().parent.parent
DEFAULT_OUT = REPO / "web" / "src" / "data"

SNAPSHOT_URL = (
    "https://github.com/knam2609/gridcast-au/releases/download/m6-snapshot/"
    "gridcast-snapshot-dd0fa727a888.zip"
)
SNAPSHOT_SHA256 = "dd0fa727a88873513c8f073914234e8e4eba81c192f1c5f7a857722ba8d196c1"
#: The demo's id for each holdout window, by the snapshot's label for it.
WINDOWS = {
    "median-error day": "typical",
    "seeded draw": "random",
    "largest severe event": "spike",
    "highest-error day": "worst",
}
NEM = dt.timedelta(hours=10)
DAY = dt.timedelta(days=1)
INTERVALS = 288
#: Every sixth 5-minute interval: the ones ending on the hour and half-hour.
HALF_HOURS = slice(5, None, 6)

PERSONAL = "perplexity.personal.loss"
GENERAL = "perplexity.general_weighted.loss"
CHAT_SHARES = (0, 25, 50, 100)

EDGER_REPORT = "artifacts/edger-training/promoted/edger_policy_current_report.json"
#: The model the knowledge base describes. A later promotion needs new text there too.
EDGER_MODEL = "edger_v2_candidate_20261123-L_c3"


class DemoDataError(Exception):
    """The input isn't what the demo was designed for."""


def _iso(time: dt.datetime) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ")


def _half_hours(rows: list[dict[str, Any]], key: str) -> list[int]:
    return [round(row[key]) for row in rows[HALF_HOURS]]


def _full_day(rows: list[dict[str, Any]], time_key: str, start: dt.datetime) -> None:
    """Refuse a day with a gap: every value's position is its time."""
    expected = [_iso(start + dt.timedelta(minutes=5 * (i + 1))) for i in range(INTERVALS)]
    if [row[time_key] for row in rows] != expected:
        raise DemoDataError(f"the 24 hours from {_iso(start)} are not {INTERVALS} full intervals")


def gridcast(snapshot: Path, sha256: str = SNAPSHOT_SHA256) -> dict[str, Any]:
    with snapshot.open("rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
    if digest != sha256:
        raise DemoDataError(f"{snapshot.name} has SHA-256 {digest}, expected {sha256}")

    with zipfile.ZipFile(snapshot) as archive:
        manifest = json.loads(archive.read("manifest.json"))

        def get(path: str) -> dict[str, Any]:
            return json.loads(archive.read(manifest["requests"][path]["member"]))

        def actuals(start: dt.datetime) -> list[dict[str, Any]]:
            rows = get(f"/v1/actuals?end={_iso(start + DAY)}&start={_iso(start)}")["intervals"]
            _full_day(rows, "interval_end", start)
            return rows

        days = {}
        for window in manifest["info"]["windows"]:
            if window["split"] != "holdout":
                continue
            midnight = dt.datetime.fromisoformat(window["day"]) - NEM
            forecast = get(f"/v1/forecasts/demand?issue_time={_iso(midnight)}")
            if forecast["split"] != "holdout" or forecast["unit"] != "MW":
                raise DemoDataError(f"{window['day']}: not a holdout forecast in MW")
            leads = forecast["leads"]
            _full_day(leads, "target_end", midnight)
            days[WINDOWS[window["label"]]] = {
                "date": window["day"],
                "before": _half_hours(actuals(midnight - DAY), "demand_mw"),
                "actual": _half_hours(actuals(midnight), "demand_mw"),
                "model": _half_hours(leads, "point_mw"),
                "low": _half_hours(leads, "lo80_mw"),
                "high": _half_hours(leads, "hi80_mw"),
            }
    if set(days) != set(WINDOWS.values()):
        raise DemoDataError(f"holdout windows found: {sorted(days)}")
    return {
        "source": {"url": SNAPSHOT_URL, "sha256": sha256},
        "days": {name: days[name] for name in WINDOWS.values()},
    }


def minime(repo: Path) -> dict[str, Any]:
    base = json.loads((repo / "reports/noise_floor/p1-eval.json").read_text("utf-8"))
    study = json.loads((repo / "reports/e1/paired.json").read_text("utf-8"))
    key = "eval_config_fingerprint"
    if base["eval"][key] != study["eval"][key] or base["eval"]["split"] != study["eval"]["split"]:
        raise DemoDataError("the base models and the study were scored differently")

    def perplexity(share: int, metric: str) -> float:
        # The study reports each arm's change from the pretrained model it started from.
        change = study["from_base"][str(share)][metric]
        if len(change["changes"]) != base["metrics"][metric]["n"]:
            raise DemoDataError(f"{share}% chat: not every base model has a run")
        return round(math.exp(base["metrics"][metric]["mean"] + change["mean"]), 1)

    return {
        "source": {
            "url": "https://github.com/knam2609/minime",
            "files": ["reports/noise_floor/p1-eval.json", "reports/e1/paired.json"],
        },
        "runs": study["n_bases"],
        "mixes": [
            {"chat": s, "voice": perplexity(s, PERSONAL), "general": perplexity(s, GENERAL)}
            for s in CHAT_SHARES
        ],
    }


def edge_royale(repo: Path) -> dict[str, Any]:
    report = json.loads((repo / EDGER_REPORT).read_text("utf-8"))
    if report["promoted_model_id"] != EDGER_MODEL:
        raise DemoDataError(f"the promoted model is {report['promoted_model_id']}")
    new = report["matchups"]["heuristic"]
    games = new["games"]
    # The demo draws one square per game, won or lost.
    if new["wins"] + new["losses"] != games:
        raise DemoDataError("the new model's games are not all wins and losses")

    # The old model's reference run is published as its score alone, over as many games
    # (a win scores 1, a draw 0.5). The run itself had no draws: 104 won, 96 lost.
    old_wins = report["gates"]["frozen_league"]["champion_reference_mean"] * games
    if not math.isclose(old_wins, round(old_wins), abs_tol=1e-6):
        raise DemoDataError(f"the old model's score is not a whole number of wins: {old_wins}")

    return {
        "source": {"url": "https://github.com/knam2609/edge_royale", "files": [EDGER_REPORT]},
        "games": games,
        "wins": {"old": round(old_wins), "new": new["wins"]},
    }


def dump(data: dict[str, Any]) -> str:
    """JSON with one line per list of numbers, so a change is readable in a diff."""

    def block(value: Any, indent: str) -> str:
        if isinstance(value, dict) and any(isinstance(v, (dict, list)) for v in value.values()):
            inner = indent + "  "
            items = (f"{inner}{json.dumps(k)}: {block(v, inner)}" for k, v in value.items())
            return "{\n" + ",\n".join(items) + f"\n{indent}}}"
        if isinstance(value, list) and value and isinstance(value[0], dict):
            inner = indent + "  "
            return "[\n" + ",\n".join(inner + json.dumps(v) for v in value) + f"\n{indent}]"
        return json.dumps(value)

    return block(data, "") + "\n"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build the data behind the project demos.")
    parser.add_argument("--gridcast", type=Path, help=f"the snapshot from {SNAPSHOT_URL}")
    parser.add_argument("--minime", type=Path, help="a checkout of the MiniMe repository")
    parser.add_argument("--edge-royale", type=Path, help="a checkout of edge_royale's main")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    args = parser.parse_args(argv)
    if not args.gridcast and not args.minime and not args.edge_royale:
        parser.error("nothing to build: give --gridcast, --minime or --edge-royale")

    try:
        built = {}
        if args.gridcast:
            built["gridcast-demo.json"] = gridcast(args.gridcast)
        if args.minime:
            built["minime-demo.json"] = minime(args.minime)
        if args.edge_royale:
            built["edge-royale-demo.json"] = edge_royale(args.edge_royale)
    except (OSError, KeyError, ValueError, zipfile.BadZipFile, DemoDataError) as error:
        print(f"build_demo_data: {type(error).__name__}: {error}", file=sys.stderr)
        return 2

    args.out.mkdir(parents=True, exist_ok=True)
    for name, data in built.items():
        (args.out / name).write_text(dump(data), "utf-8")
        print(f"wrote {args.out / name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
