"""Secrets and generated files stay out of git (AGENTS.md rule 7).

Asks git itself, so a broken .gitignore pattern (such as a "#" comment after a pattern,
which git treats as part of the pattern) fails here instead of leaking a file.
"""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[2]
GIT = shutil.which("git")

MUST_BE_IGNORED = [
    "private_terms.txt",
    "tools/private_terms.txt",
    ".env",
    "api/.env.production",
    "secrets/hmac.key",
    "deploy/secrets.env",
    "infra/cloudflared/tunnel-credentials.json",
    "server.key",
    "cert.pem",
    "knowledge/dist/index.json",
    "knowledge/dist/index.json.sha256",
    "logs/api.log",
    "tools/evals/runs/20261213T000000Z.json",
    "chat.sqlite",
    "infra/terraform/prod.tfvars",
    "infra/terraform/terraform.tfstate",
    "infra/terraform/terraform.tfstate.backup",
    "infra/terraform/terraform.tfvars",
    "infra/terraform/.terraform/providers/registry.terraform.io/x",
]

MUST_BE_TRACKABLE = [
    ".env.example",
    "knowledge/profile.md",
    "knowledge/snapshots/briefly/chat.png",
    "infra/terraform/prod.tfvars.example",
    "infra/terraform/terraform.tfvars.example",
    "infra/terraform/.terraform.lock.hcl",
    "infra/cloudflared/config.yml.in",
    "api/config/prod.toml.in",
    "tools/kb_lint.py",
]


def is_ignored(path: str) -> bool:
    assert GIT, "git is not installed"
    # --no-index: judge the pattern itself, even for a path that is already tracked.
    result = subprocess.run(  # noqa: S603 (fixed argv, no shell)
        [GIT, "check-ignore", "--quiet", "--no-index", path],
        cwd=REPO,
        capture_output=True,
        check=False,
    )
    if result.returncode not in (0, 1):  # 128 = not a git repository, or a git error
        raise RuntimeError(result.stderr.decode(errors="replace"))
    return result.returncode == 0


@pytest.mark.parametrize("path", MUST_BE_IGNORED)
def test_secret_and_generated_paths_are_ignored(path):
    assert is_ignored(path)


@pytest.mark.parametrize("path", MUST_BE_TRACKABLE)
def test_public_paths_are_not_ignored(path):
    assert not is_ignored(path)


def test_gitignore_has_no_trailing_comments():
    for n, line in enumerate((REPO / ".gitignore").read_text().splitlines(), start=1):
        stripped = line.strip()
        assert stripped.startswith("#") or "#" not in stripped, f".gitignore:{n}"
