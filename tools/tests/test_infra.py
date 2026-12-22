"""The Mac's service files agree with each other and keep everything on loopback.

infra/launchd/*.plist, infra/cloudflared/config.yml.in, infra/macos/install.sh and
api/config/prod.toml.in each name the same ports, paths and users. These tests read them
all and fail if one drifts, or if anything would listen beyond 127.0.0.1 (AGENTS.md
rule 6) or run as anyone but the `portfolio` user.
"""

from __future__ import annotations

import hashlib
import json
import plistlib
import re
import shutil
import subprocess
import tomllib
from pathlib import Path
from urllib.parse import urlsplit

import pytest
import yaml

REPO = Path(__file__).resolve().parents[2]
INFRA = REPO / "infra"
INSTALL = INFRA / "macos" / "install.sh"
PROD_TEMPLATE = REPO / "api" / "config" / "prod.toml.in"
TUNNEL_TEMPLATE = INFRA / "cloudflared" / "config.yml.in"
PLISTS = sorted((INFRA / "launchd").glob("*.plist"))

DOMAIN = "example.dev"
TUNNEL_ID = "c1744f8b-faa1-48a4-9e5c-02ac921467fa"
SERVICE_HOME = "/Users/portfolio"


def shell_var(name: str) -> str:
    """A NAME=value line from install.sh, with $OTHER references expanded."""
    text = INSTALL.read_text()
    found = re.search(rf'^{name}=("[^"]*"|\S+)$', text, re.MULTILINE)
    assert found, f"install.sh has no {name}="
    value = found.group(1).strip('"')
    return re.sub(r"\$(\w+)", lambda m: shell_var(m.group(1)), value)


def prod() -> dict:
    return tomllib.loads(PROD_TEMPLATE.read_text().replace("@DOMAIN@", DOMAIN))


def tunnel() -> dict:
    text = TUNNEL_TEMPLATE.read_text()
    text = text.replace("@DOMAIN@", DOMAIN).replace("@TUNNEL_ID@", TUNNEL_ID)
    return yaml.safe_load(text)


def plist(daemon: str) -> dict:
    path = INFRA / "launchd" / f"{shell_var('LABEL_PREFIX')}.{daemon}.plist"
    return plistlib.loads(path.read_bytes())


def is_loopback(host: str) -> bool:
    return host in {"127.0.0.1", "::1", "[::1]", "localhost"}


def test_one_plist_per_daemon_the_script_installs():
    daemons = set(shell_var("DAEMONS").split())
    assert daemons == {"ollama", "api", "cloudflared"}
    names = {p.name for p in PLISTS}
    assert names == {f"{shell_var('LABEL_PREFIX')}.{d}.plist" for d in daemons}


@pytest.mark.parametrize("path", PLISTS, ids=lambda p: p.stem)
def test_every_daemon_runs_unprivileged_and_restarts(path: Path):
    job = plistlib.loads(path.read_bytes())
    assert job["Label"] == path.stem
    assert job["UserName"] == shell_var("SERVICE_USER") == "portfolio"
    assert job["GroupName"] == "portfolio"
    assert job["RunAtLoad"] is True
    assert job["KeepAlive"] is True
    # New files (the audit log, logs, secrets) readable by the service only.
    assert job["Umask"] == 0o077
    program = job["ProgramArguments"][0]
    assert program.startswith("/") and ".." not in program
    daemon = path.stem.rsplit(".", 1)[1]
    for key in ("StandardOutPath", "StandardErrorPath"):
        # install.sh creates exactly this file, owned by the service, in a root-owned dir.
        assert job[key] == f"{shell_var('LOGS')}/{daemon}.log"
    assert job["EnvironmentVariables"]["HOME"] == SERVICE_HOME
    assert "sudo" not in program


def test_ollama_is_loopback_only_and_matches_the_api_config():
    env = plist("ollama")["EnvironmentVariables"]
    host, port = env["OLLAMA_HOST"].rsplit(":", 1)
    assert is_loopback(host)
    url = urlsplit(prod()["ollama"]["url"])
    assert (url.hostname, url.port) == (host, int(port))
    # The development Ollama keeps 11434; the service's own instance must not clash.
    assert int(port) != 11434
    # The model store is root-owned and read-only to the service.
    assert env["OLLAMA_MODELS"] == shell_var("MODELS") == f"{SERVICE_HOME}/models"
    assert env["OLLAMA_NOPRUNE"] == "1"
    limits = prod()["limits"]
    assert int(env["OLLAMA_NUM_PARALLEL"]) == limits["max_concurrent"]
    assert int(env["OLLAMA_MAX_QUEUE"]) == limits["max_queued"]


def test_api_daemon_reads_the_config_the_script_installs():
    args = plist("api")["ProgramArguments"]
    prefix = shell_var("PREFIX")
    assert args == [f"{prefix}/bin/portfolio-api", "--config", f"{prefix}/etc/api.toml"]
    assert '"$PREFIX/etc/api.toml"' in INSTALL.read_text()
    assert '"$PREFIX/bin/portfolio-api"' in INSTALL.read_text()


def test_prod_config_keeps_secrets_with_the_service_and_code_with_root():
    config = prod()
    secrets = shell_var("SECRETS")
    assert secrets == f"{SERVICE_HOME}/secrets"
    assert config["turnstile"]["secret_file"] == f"{secrets}/turnstile_secret"
    assert config["audit"]["ip_key_file"] == f"{secrets}/ip_hash_key"
    assert config["guard"]["denylist_file"] == f"{secrets}/private_terms.txt"
    assert config["audit"]["db"].startswith(f"{SERVICE_HOME}/data/")
    assert config["retrieval"]["index"] == f"{shell_var('PREFIX')}/share/index.json"
    assert config["turnstile"]["allow_test_keys"] is False
    assert config["server"]["allowed_origins"] == [f"https://{DOMAIN}"]
    assert config["turnstile"]["hostnames"] == [DOMAIN]
    # install.sh writes every secret the config names.
    text = INSTALL.read_text()
    for name in ("turnstile_secret", "ip_hash_key", "private_terms.txt"):
        assert f"write_secret {name}" in text


def test_tunnel_reaches_only_the_api():
    config = tunnel()
    assert config["tunnel"] == TUNNEL_ID
    assert config["credentials-file"] == f"{shell_var('SECRETS')}/tunnel.json"
    assert "write_secret tunnel.json" in INSTALL.read_text()
    assert config["no-autoupdate"] is True
    assert is_loopback(config["metrics"].rsplit(":", 1)[0])

    *rules, last = config["ingress"]
    # The catch-all comes last and serves nothing.
    assert last == {"service": "http_status:404"}
    assert rules == [{"hostname": f"api.{DOMAIN}", "service": f"http://{prod()['server']['bind']}"}]
    assert is_loopback(urlsplit(rules[0]["service"]).hostname)


def test_cloudflared_daemon_uses_the_installed_config():
    args = plist("cloudflared")["ProgramArguments"]
    assert args[0] == "/opt/homebrew/bin/cloudflared"
    assert args[1:] == ["tunnel", "--config", f"{shell_var('PREFIX')}/etc/cloudflared.yml", "run"]
    assert '"$PREFIX/etc/cloudflared.yml"' in INSTALL.read_text()


def test_nothing_binds_every_interface():
    paths = [*INFRA.rglob("*"), PROD_TEMPLATE, REPO / "api" / "config" / "dev.toml"]
    for path in paths:
        if not path.is_file() or ".terraform" in path.parts:
            continue
        text = path.read_text(errors="ignore")
        for bad in ("0.0.0.0", "[::]:"):  # noqa: S104 (what the test looks for)
            assert bad not in text, f"{path.relative_to(REPO)} mentions {bad}"


def test_templates_have_only_the_placeholders_install_fills():
    assert set(re.findall(r"@[A-Z_]+@", PROD_TEMPLATE.read_text())) == {"@DOMAIN@"}
    assert set(re.findall(r"@[A-Z_]+@", TUNNEL_TEMPLATE.read_text())) == {
        "@DOMAIN@",
        "@TUNNEL_ID@",
    }


SH = shutil.which("sh")


@pytest.mark.skipif(SH is None, reason="no sh")
@pytest.mark.parametrize("script", sorted((INFRA / "macos").glob("*.sh")), ids=lambda p: p.name)
def test_scripts_parse_and_are_executable(script: Path):
    assert script.stat().st_mode & 0o111, f"{script.name} is not executable"
    subprocess.run([SH, "-n", str(script)], check=True)  # noqa: S603 (fixed argv, no shell)
    if shellcheck := shutil.which("shellcheck"):
        subprocess.run([shellcheck, "-s", "sh", str(script)], check=True)  # noqa: S603


def test_install_script_stops_at_the_first_error_and_ignores_callers_path():
    text = INSTALL.read_text()
    assert re.search(r"^set -eu$", text, re.MULTILINE)
    assert re.search(r"^PATH=/usr/bin:/bin:/usr/sbin:/sbin", text, re.MULTILINE)


def test_root_never_writes_into_a_directory_the_service_owns():
    """A directory the service owns is one it can fill with symlinks, so a root write there
    could be redirected anywhere on the disk. The service owns only data/ and .ollama/,
    and install.sh writes nothing inside them."""
    text = INSTALL.read_text()
    service_owned = re.findall(
        r'for dir in ([^\n]*); do\n\s*install -d -o "\$SERVICE_USER"', text, re.MULTILINE
    )
    assert service_owned == ['"$SERVICE_HOME/data" "$SERVICE_HOME/.ollama"']
    code = [line for line in text.splitlines() if not line.lstrip().startswith("#")]
    for line in code:
        assert "$SERVICE_HOME/data/" not in line, line
        assert "$SERVICE_HOME/.ollama/" not in line, line
    # Its home and the model store are root's; secrets and logs it can read, not change.
    assert re.search(
        r'"\$SERVICE_HOME" "\$MODELS"; do\n\s*install -d -o root -g wheel -m 755 "\$dir"', text
    )
    assert re.search(
        r'for dir in "\$SECRETS" "\$LOGS"; do\n\s*install -d -o root -g "\$SERVICE_USER" -m 750',
        text,
    )
    assert 'chown -R root:wheel "$MODELS"' in text


def copy_model(tmp_path: Path, name: str, digest: str) -> subprocess.CompletedProcess[str]:
    """Run install.sh's own copy_model on throwaway stores. Only `install -o root` is
    replaced (it needs root): the stand-in makes the same directories."""
    text = INSTALL.read_text()
    functions = [
        re.search(rf"^{fn}\(\) {{.*?^}}$", text, re.MULTILINE | re.DOTALL).group(0)
        for fn in ("die", "say", "copy_model")
    ]
    script = "\n".join(
        [
            "set -eu",
            'install() { shift 7; mkdir -p "$@"; }',  # install -d -o root -g wheel -m 755
            *functions,
            'CALLER_MODELS=$1 MODELS=$2; copy_model "$3" "$4"',
        ]
    )
    args = [str(tmp_path / "caller"), str(tmp_path / "service"), name, digest]
    return subprocess.run(  # noqa: S603
        ["/bin/sh", "-c", script, "install.sh", *args], capture_output=True, text=True, check=False
    )


def put(path: Path, content: bytes) -> str:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content)
    return hashlib.sha256(content).hexdigest()


def store_with_gemma(tmp_path: Path, listed_digest: str | None = None) -> str:
    """A caller's store laid out like Ollama 0.40's: the upstream manifest is a blob, the
    local manifest names it as a layer, and manifests-v2 lists it by digest."""
    caller = tmp_path / "caller"
    upstream = b'{"upstream": true}'
    pinned = hashlib.sha256(upstream).hexdigest()
    put(caller / "blobs" / f"sha256-{pinned}", upstream)
    local = json.dumps({"layers": [{"digest": f"sha256:{pinned}"}]}).encode()
    put(caller / "manifests/registry.ollama.ai/library/gemma4/12b", local)
    builds = [{"digest": f"sha256:{'0' * 64}"}, {"digest": f"sha256:{listed_digest or pinned}"}]
    listing = json.dumps({"manifests": builds}).encode()
    put(caller / "manifests-v2/ollama.com/library/gemma4/12b", listing)
    return pinned


def test_model_copy_includes_the_manifest_that_gives_the_pinned_digest(tmp_path: Path):
    digest = store_with_gemma(tmp_path)
    result = copy_model(tmp_path, "gemma4:12b", digest)
    assert result.returncode == 0, result.stderr
    for rel in (
        f"blobs/sha256-{digest}",
        "manifests/registry.ollama.ai/library/gemma4/12b",
        "manifests-v2/ollama.com/library/gemma4/12b",
    ):
        copied = tmp_path / "service" / rel
        assert copied.read_bytes() == (tmp_path / "caller" / rel).read_bytes(), rel


def test_model_copy_always_leaves_a_v2_folder(tmp_path: Path):
    """The store is read-only to Ollama, which fails every request if it can't create it."""
    manifest = tmp_path / "caller/manifests/registry.ollama.ai/library/nomic-embed-text/latest"
    digest = put(manifest, b'{"layers": []}')
    # An empty layer list has no blobs to find, and grep's "no match" must not stop the copy.
    result = copy_model(tmp_path, "nomic-embed-text:latest", digest)
    assert result.returncode == 0, result.stderr
    assert (tmp_path / "service/manifests-v2").is_dir()


def test_model_copy_refuses_a_listing_without_the_pinned_build(tmp_path: Path):
    digest = store_with_gemma(tmp_path, listed_digest="f" * 64)
    result = copy_model(tmp_path, "gemma4:12b", digest)
    assert result.returncode != 0
    assert "does not list the build the API pins" in result.stderr
    assert not (tmp_path / "service").exists()
