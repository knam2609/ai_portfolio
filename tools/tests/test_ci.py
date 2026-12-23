"""CI checks knowledge/ for private terms on every run that can, and Dependabot stays slow.

GitHub gives Dependabot's pull requests none of the Actions secrets, so the private-terms
denylist (KB_PRIVATE_TERMS, AGENTS.md rule 1) cannot run on them. ci.yml skips it only for
those pull requests, and only after checking that they leave knowledge/ exactly as main
has it. These tests pin the workflow down and run that guard against real merge commits.

They also check .github/dependabot.yml: every ecosystem waits 7 days before proposing a
release, and ignore rules skip only major versions.
"""

from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path

import pytest
import yaml

REPO = Path(__file__).resolve().parents[2]
CI = REPO / ".github" / "workflows" / "ci.yml"
DEPENDABOT = REPO / ".github" / "dependabot.yml"

IS_DEPENDABOT = "github.event.pull_request.user.login == 'dependabot[bot]'"
NOT_DEPENDABOT = "github.event.pull_request.user.login != 'dependabot[bot]'"
GUARD = "knowledge/ is unchanged (Dependabot pull request)"
LINT_WITHOUT_TERMS = "kb_lint without private terms (Dependabot pull request)"

GIT = shutil.which("git")
BASH = shutil.which("bash")


def tools_steps() -> list[dict]:
    return yaml.safe_load(CI.read_text())["jobs"]["tools"]["steps"]


def named(name: str) -> dict:
    found = [s for s in tools_steps() if s.get("name") == name]
    assert len(found) == 1, f"ci.yml tools job has {len(found)} steps named {name!r}"
    return found[0]


def test_the_full_kb_lint_runs_on_everything_but_dependabot_pull_requests():
    full = [s for s in tools_steps() if "--require-denylist" in s.get("run", "")]
    assert len(full) == 1
    step = full[0]
    assert step["if"] == NOT_DEPENDABOT
    assert step["env"]["KB_PRIVATE_TERMS"] == "${{ secrets.KB_PRIVATE_TERMS }}"
    assert '--denylist "$RUNNER_TEMP/private_terms.txt"' in step["run"]


def test_only_the_full_kb_lint_is_given_the_private_terms():
    assert CI.read_text().count("secrets.KB_PRIVATE_TERMS") == 1
    holders = [s["name"] for s in tools_steps() if "KB_PRIVATE_TERMS" in s.get("env", {})]
    assert holders == ["kb_lint (knowledge/ is public-only, AGENTS.md rule 1)"]


def test_dependabot_pull_requests_check_knowledge_is_unchanged_then_lint():
    steps = tools_steps()
    dependabot_only = [s["name"] for s in steps if s.get("if") == IS_DEPENDABOT]
    assert dependabot_only == [GUARD, LINT_WITHOUT_TERMS]
    assert named(LINT_WITHOUT_TERMS)["run"].strip() == "uv run python tools/kb_lint.py"
    # No other condition can switch a step off.
    assert {s["if"] for s in steps if "if" in s} == {IS_DEPENDABOT, NOT_DEPENDABOT}


def test_no_check_is_allowed_to_fail_quietly():
    workflow = yaml.safe_load(CI.read_text())
    for name, job in workflow["jobs"].items():
        assert "continue-on-error" not in job, name
        for step in job.get("steps", []):
            assert "continue-on-error" not in step, (name, step.get("name"))


def test_pip_audit_ignores_one_advisory_and_the_code_it_is_about_is_never_used():
    """CVE-2026-137940 needs ImageMath. If a tool starts using it, the exception must go."""
    words = named("pip-audit")["run"].split()
    ignored = [words[i + 1] for i, word in enumerate(words) if word.startswith("--ignore")]
    assert ignored == ["CVE-2026-137940"]
    scripts = [p for p in (REPO / "tools").rglob("*.py") if p != Path(__file__).resolve()]
    assert REPO / "tools" / "clean_image.py" in scripts
    assert [p.name for p in scripts if "ImageMath" in p.read_text()] == []


def test_checkout_keeps_the_merge_commits_base():
    checkout = tools_steps()[0]
    assert checkout["uses"].startswith("actions/checkout@")
    depth = checkout["with"]["fetch-depth"]
    assert depth == 0 or depth >= 2  # 0 fetches everything


# The guard, run on real git history. GitHub checks a pull request out as a merge commit
# (refs/pull/N/merge): first parent = main, second parent = the pull request's head.

GIT_ENV = {
    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "ci-test",
    "GIT_AUTHOR_EMAIL": "ci-test@example.invalid",
    "GIT_COMMITTER_NAME": "ci-test",
    "GIT_COMMITTER_EMAIL": "ci-test@example.invalid",
}


def git(repo: Path, *args: str) -> None:
    subprocess.run([GIT, *args], cwd=repo, env=GIT_ENV, check=True, capture_output=True)  # noqa: S603


def commit(repo: Path, files: dict[str, str | None], message: str) -> None:
    for name, text in files.items():
        path = repo / name
        if text is None:
            path.unlink()
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", message)


def pull_request(
    tmp_path: Path,
    pr_changes: dict[str, str | None],
    main_changes: dict[str, str | None] | None = None,
) -> Path:
    repo = tmp_path / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    commit(repo, {"knowledge/about.md": "public\n", "api/Cargo.lock": "serde 1\n"}, "main")
    git(repo, "switch", "-q", "-c", "pr")
    commit(repo, pr_changes, "pull request")
    git(repo, "switch", "-q", "main")
    if main_changes:
        commit(repo, main_changes, "main moved on")
    git(repo, "merge", "-q", "--no-ff", "-m", "merge", "pr")
    return repo


def run_guard(repo: Path) -> subprocess.CompletedProcess[str]:
    script = named(GUARD)["run"]
    return subprocess.run(  # noqa: S603
        [BASH, "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
        cwd=repo,
        env=GIT_ENV,
        capture_output=True,
        text=True,
        check=False,
    )


@pytest.mark.skipif(GIT is None or BASH is None, reason="needs git and bash")
@pytest.mark.parametrize(
    ("pr_changes", "main_changes"),
    [
        ({"api/Cargo.lock": "serde 2\n"}, None),
        # main changed knowledge/ after the pull request branched: not the PR's change.
        ({"api/Cargo.lock": "serde 2\n"}, {"knowledge/about.md": "public, updated\n"}),
    ],
    ids=["lockfile-only", "main-moved-on"],
)
def test_the_guard_passes_a_pull_request_that_leaves_knowledge_alone(
    tmp_path, pr_changes, main_changes
):
    result = run_guard(pull_request(tmp_path, pr_changes, main_changes))
    assert result.returncode == 0, result.stdout + result.stderr


@pytest.mark.skipif(GIT is None or BASH is None, reason="needs git and bash")
@pytest.mark.parametrize(
    "pr_changes",
    [
        {"knowledge/about.md": "public\nphone 0400 000 000\n"},
        {"knowledge/new.md": "anything\n", "api/Cargo.lock": "serde 2\n"},
        {"knowledge/about.md": None},
    ],
    ids=["edits", "adds", "deletes"],
)
def test_the_guard_fails_a_pull_request_that_touches_knowledge(tmp_path, pr_changes):
    result = run_guard(pull_request(tmp_path, pr_changes))
    assert result.returncode != 0
    assert "changes knowledge/" in result.stdout


@pytest.mark.skipif(GIT is None or BASH is None, reason="needs git and bash")
def test_the_guard_fails_when_head_is_not_a_merge_commit(tmp_path):
    # Without the merge commit, HEAD^1 would cover only the last commit, not the whole PR.
    repo = tmp_path / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    commit(repo, {"knowledge/about.md": "public\n"}, "first")
    commit(repo, {"knowledge/about.md": "public\nprivate\n"}, "touches knowledge")
    commit(repo, {"api/Cargo.lock": "serde 2\n"}, "lockfile")
    result = run_guard(repo)
    assert result.returncode != 0
    assert "merge commit" in result.stdout


# Dependabot.


def dependabot_updates() -> list[dict]:
    return yaml.safe_load(DEPENDABOT.read_text())["updates"]


def test_every_dependabot_ecosystem_waits_seven_days():
    for update in dependabot_updates():
        cooldown = update.get("cooldown", {})
        days = {k: v for k, v in cooldown.items() if k.endswith("-days")}
        assert days.get("default-days", 0) >= 7, update["package-ecosystem"]
        assert all(v >= 7 for v in days.values()), update["package-ecosystem"]


def test_dependabot_ignore_rules_skip_only_major_versions():
    for update in dependabot_updates():
        for rule in update.get("ignore", []):
            assert rule.get("update-types") == ["version-update:semver-major"], rule
            assert "versions" not in rule, rule
