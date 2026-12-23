#!/bin/sh
# Install the chat service on this Mac (docs/PLAN.md, "Infra and hardening of the Mac";
# the runbook is infra/README.md). Run it with sudo from your own account:
#
#   sudo infra/macos/install.sh setup               user + models + secrets + config
#   sudo infra/macos/install.sh api BINARY INDEX    install a release (make release does this)
#   sudo infra/macos/install.sh services            install and (re)start the three daemons
#   sudo infra/macos/install.sh status              what is running and listening
#   sudo infra/macos/install.sh stop                stop the daemons (the site shows its FAQ)
#
# The steps inside setup can also be run alone: user, models, secrets, config.
#
# Layout. Root never writes into a directory the service owns: if it did, a compromised
# service could plant a symlink there and turn the next install into a root write
# anywhere. So the service owns only data/ (the audit log) and .ollama/ (Ollama's key),
# and this script never touches what is inside them.
#   /usr/local/ai-portfolio/{bin,etc,share}   root:wheel 0755   code, config, index
#   /Users/portfolio                          root:wheel 0755   the service's home
#   /Users/portfolio/secrets                  root:portfolio 0750, files portfolio 0600
#   /Users/portfolio/models                   root:wheel 0755   the pinned models, read-only
#   /Users/portfolio/logs                     root:portfolio 0750, files portfolio 0600
#   /Users/portfolio/{data,.ollama}           portfolio 0700    the service's own state
#   /Library/LaunchDaemons/io.github.knam2609.portfolio.*.plist
#
# Values from Terraform (domain, tunnel ID, secrets) are read with `terraform output` as
# you, not as root, and secrets go straight into their files: never into a temporary
# file elsewhere, an argument list or the environment.
set -eu

# Root must not trust the caller's PATH.
PATH=/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin
export PATH
umask 022

SERVICE_USER=portfolio
SERVICE_HOME=/Users/portfolio
SECRETS=$SERVICE_HOME/secrets
MODELS=$SERVICE_HOME/models
LOGS=$SERVICE_HOME/logs
PREFIX=/usr/local/ai-portfolio
LABEL_PREFIX=io.github.knam2609.portfolio
DAEMONS="ollama api cloudflared"
REPO=$(cd "$(dirname "$0")/../.." && pwd -P)
TF_DIR=$REPO/infra/terraform
PROD_TEMPLATE=$REPO/api/config/prod.toml.in
TUNNEL_TEMPLATE=$REPO/infra/cloudflared/config.yml.in

die() {
    printf 'install.sh: %s\n' "$*" >&2
    exit 1
}

say() {
    printf '==> %s\n' "$*"
}

require_root() {
    [ "$(id -u)" -eq 0 ] || die "run with sudo"
    [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != root ] ||
        die "run with sudo from your own account (Terraform's state and your models are there)"
}

# Run a command as the person who ran sudo.
as_caller() {
    sudo -u "$SUDO_USER" -H "$@"
}

tf_output() {
    as_caller terraform -chdir="$TF_DIR" output -raw "$1" ||
        die "no Terraform output '$1': run terraform apply in infra/terraform first"
}

valid_domain() {
    printf '%s\n' "$1" | grep -Eqx '([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}' &&
        [ "$1" != yourname.dev ]
}

valid_uuid() {
    printf '%s\n' "$1" | grep -Eqx '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
}

# Write stdin to $SECRETS/$1, owned by the service and mode 0600, replacing any old file
# in one step. Refuses empty input. $SECRETS is root-owned, so nothing in it can be a
# planted symlink.
write_secret() {
    tmp=$(mktemp "$SECRETS/.new.XXXXXX")
    if ! (umask 077 && cat >"$tmp") || [ ! -s "$tmp" ]; then
        rm -f "$tmp"
        die "no value for secret $1"
    fi
    chown "$SERVICE_USER:$SERVICE_USER" "$tmp"
    chmod 600 "$tmp"
    mv -f "$tmp" "$SECRETS/$1"
    say "wrote $SECRETS/$1"
}

# Install a file root-owned and world-readable, replacing the old one in one step.
install_root_file() { # mode source dest
    tmp=$(mktemp "$(dirname "$3")/.new.XXXXXX")
    cp "$2" "$tmp"
    chown root:wheel "$tmp"
    chmod "$1" "$tmp"
    mv -f "$tmp" "$3"
}

# Fill in @NAME@ placeholders and refuse to install a file that still has one.
render() { # template dest [sed expressions...]
    template=$1
    dest=$2
    shift 2
    tmp=$(mktemp "$(dirname "$dest")/.render.XXXXXX")
    sed "$@" "$template" >"$tmp"
    if grep -Eq '@[A-Z_]+@' "$tmp"; then
        rm -f "$tmp"
        die "unfilled placeholder in $template"
    fi
    chown root:wheel "$tmp"
    chmod 644 "$tmp"
    mv -f "$tmp" "$dest"
    say "installed $dest"
}

loaded() {
    launchctl print "system/$LABEL_PREFIX.$1" >/dev/null 2>&1
}

free_id() {
    used=$( (dscl . -list /Users UniqueID; dscl . -list /Groups PrimaryGroupID) | awk '{print $2}')
    id=400
    while [ "$id" -lt 500 ]; do
        if ! printf '%s\n' "$used" | grep -qx "$id"; then
            echo "$id"
            return
        fi
        id=$((id + 1))
    done
    die "no free ID between 400 and 499"
}

step_user() {
    if dscl . -read "/Users/$SERVICE_USER" >/dev/null 2>&1; then
        say "user $SERVICE_USER exists"
    else
        id=$(free_id)
        say "creating hidden user and group $SERVICE_USER ($id): no password, no login shell"
        dscl . -create "/Groups/$SERVICE_USER"
        dscl . -create "/Groups/$SERVICE_USER" PrimaryGroupID "$id"
        dscl . -create "/Groups/$SERVICE_USER" RealName "AI portfolio services"
        dscl . -create "/Groups/$SERVICE_USER" Password '*'
        dscl . -create "/Users/$SERVICE_USER"
        dscl . -create "/Users/$SERVICE_USER" UniqueID "$id"
        dscl . -create "/Users/$SERVICE_USER" PrimaryGroupID "$id"
        dscl . -create "/Users/$SERVICE_USER" RealName "AI portfolio services"
        dscl . -create "/Users/$SERVICE_USER" NFSHomeDirectory "$SERVICE_HOME"
        dscl . -create "/Users/$SERVICE_USER" UserShell /usr/bin/false
        dscl . -create "/Users/$SERVICE_USER" Password '*'
        dscl . -create "/Users/$SERVICE_USER" IsHidden 1
    fi
    if dseditgroup -o checkmember -m "$SERVICE_USER" admin >/dev/null 2>&1; then
        die "$SERVICE_USER is an admin; it must not be"
    fi

    for dir in "$PREFIX" "$PREFIX/bin" "$PREFIX/etc" "$PREFIX/share" "$SERVICE_HOME" "$MODELS"; do
        install -d -o root -g wheel -m 755 "$dir"
    done
    for dir in "$SECRETS" "$LOGS"; do
        install -d -o root -g "$SERVICE_USER" -m 750 "$dir"
    done
    for dir in "$SERVICE_HOME/data" "$SERVICE_HOME/.ollama"; do
        install -d -o "$SERVICE_USER" -g "$SERVICE_USER" -m 700 "$dir"
    done
    # launchd appends the daemons' output here; the files exist up front so they belong
    # to the service whichever account launchd opens them as.
    for daemon in $DAEMONS; do
        [ -f "$LOGS/$daemon.log" ] ||
            install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 600 /dev/null "$LOGS/$daemon.log"
    done
    say "directories ready"
}

# A key from prod.toml.in's [ollama] table, e.g. chat_model.
pinned() {
    sed -n "s/^$1 = \"\\(.*\\)\"\$/\\1/p" "$PROD_TEMPLATE"
}

# Copy one model (manifest and blobs) from your Ollama store to the service's, after
# checking that it is the build the API pins. Ollama reports a model's digest as the
# sha256 of its manifest file, or, for models stored as separate tensors (gemma4), as the
# digest of the upstream manifest that the local one lists as a layer; either is accepted
# here. The API repeats the check against the service's Ollama at every start, and
# refuses to run on a mismatch.
#
# Newer versions of Ollama keep a second, small manifest for some models under
# manifests-v2/, listing the builds of the model by digest. It is copied too: without it
# Ollama reports the local manifest's own hash for gemma4, not the pinned digest. The
# folder must exist even when it is empty, because Ollama creates it if it is missing and
# fails every request when it can't.
#
# The service's store is root-owned and read-only to it (Ollama runs with
# OLLAMA_NOPRUNE=1), so a compromised service can't change the model it serves. On APFS
# `cp -c` clones the blobs: the copy takes no extra disk space.
copy_model() { # name digest
    name=$1
    digest=$2
    model=${name%:*}
    tag=${name##*:}
    [ "$tag" != "$name" ] || tag=latest
    case $model in
        */*) rel=manifests/registry.ollama.ai/$model/$tag ;;
        *) rel=manifests/registry.ollama.ai/library/$model/$tag ;;
    esac
    src=$CALLER_MODELS/$rel
    [ -f "$src" ] || die "$name is not in $CALLER_MODELS: run 'ollama pull $name' first"
    actual=$(shasum -a 256 "$src" | awk '{print $1}')
    [ "$actual" = "$digest" ] || grep -q "\"sha256:$digest\"" "$src" ||
        die "$name in $CALLER_MODELS is not the build the API pins ($digest, api/config/*.toml)"
    list=manifests-v2/ollama.com/${rel#manifests/registry.ollama.ai/}
    if [ -f "$CALLER_MODELS/$list" ]; then
        grep -q "\"sha256:$digest\"" "$CALLER_MODELS/$list" ||
            die "$CALLER_MODELS/$list does not list the build the API pins ($digest)"
    fi

    install -d -o root -g wheel -m 755 "$MODELS/blobs" "$MODELS/manifests-v2" \
        "$(dirname "$MODELS/$rel")"
    blobs=$(grep -Eo 'sha256:[0-9a-f]{64}' "$src" | sort -u)
    for blob in $blobs; do
        file=blobs/sha256-${blob#sha256:}
        [ -f "$CALLER_MODELS/$file" ] || die "$name is missing $file"
        [ -f "$MODELS/$file" ] || cp -c "$CALLER_MODELS/$file" "$MODELS/$file" 2>/dev/null ||
            cp "$CALLER_MODELS/$file" "$MODELS/$file"
    done
    cp "$src" "$MODELS/$rel"
    if [ -f "$CALLER_MODELS/$list" ]; then
        install -d -o root -g wheel -m 755 "$(dirname "$MODELS/$list")"
        cp "$CALLER_MODELS/$list" "$MODELS/$list"
    fi
    say "copied $name (digest ${digest%"${digest#????????????}"})"
}

step_models() {
    caller_home=$(dscl . -read "/Users/$SUDO_USER" NFSHomeDirectory | awk '{print $2}')
    CALLER_MODELS=$caller_home/.ollama/models
    [ -d "$MODELS" ] || die "run '$0 user' first"
    copy_model "$(pinned chat_model)" "$(pinned chat_digest)"
    copy_model "$(pinned embed_model)" "$(pinned embed_digest)"
    chown -R root:wheel "$MODELS"
    chmod -R u=rwX,go=rX "$MODELS"
}

step_secrets() {
    [ -d "$SECRETS" ] || die "run '$0 user' first"
    tf_output turnstile_secret | write_secret turnstile_secret
    tf_output tunnel_credentials | write_secret tunnel.json
    # The audit log's IP-hash key is made here, once, and never leaves this machine.
    if [ ! -s "$SECRETS/ip_hash_key" ]; then
        openssl rand -hex 32 | write_secret ip_hash_key
    fi
    [ -s "$REPO/private_terms.txt" ] || die "no $REPO/private_terms.txt (the denylist is required in production)"
    write_secret private_terms.txt <"$REPO/private_terms.txt"
}

step_config() {
    domain=$(tf_output domain)
    valid_domain "$domain" || die "Terraform's domain '$domain' is not a real domain"
    tunnel=$(tf_output tunnel_id)
    valid_uuid "$tunnel" || die "Terraform's tunnel ID '$tunnel' is not a UUID"
    render "$PROD_TEMPLATE" "$PREFIX/etc/api.toml" -e "s/@DOMAIN@/$domain/g"
    render "$TUNNEL_TEMPLATE" "$PREFIX/etc/cloudflared.yml" \
        -e "s/@DOMAIN@/$domain/g" -e "s/@TUNNEL_ID@/$tunnel/g"
}

step_api() { # binary index
    [ $# -eq 2 ] || die "usage: $0 api BINARY INDEX_JSON"
    [ -x "$1" ] || die "no binary at $1 (cargo build --release)"
    [ -f "$2" ] && [ -f "$2.sha256" ] || die "no index at $2 (uv run python tools/build_index.py)"
    step_config
    install_root_file 755 "$1" "$PREFIX/bin/portfolio-api"
    install_root_file 644 "$2" "$PREFIX/share/index.json"
    install_root_file 644 "$2.sha256" "$PREFIX/share/index.json.sha256"
    say "installed the API and its index"
    if loaded api; then
        launchctl kickstart -k "system/$LABEL_PREFIX.api"
        say "restarted the API"
    fi
}

step_services() {
    for tool in /opt/homebrew/bin/ollama /opt/homebrew/bin/cloudflared "$PREFIX/bin/portfolio-api"; do
        [ -x "$tool" ] || die "missing $tool (brew install ollama cloudflared; make release)"
    done
    for file in api.toml cloudflared.yml; do
        [ -f "$PREFIX/etc/$file" ] || die "missing $PREFIX/etc/$file: run '$0 config'"
    done
    for daemon in $DAEMONS; do
        label=$LABEL_PREFIX.$daemon
        plist=/Library/LaunchDaemons/$label.plist
        plutil -lint "$REPO/infra/launchd/$label.plist" >/dev/null
        if loaded "$daemon"; then
            launchctl bootout "system/$label" || true
        fi
        install_root_file 644 "$REPO/infra/launchd/$label.plist" "$plist"
        launchctl enable "system/$label"
        # Right after a bootout, launchd can still be tearing the old job down.
        launchctl bootstrap system "$plist" 2>/dev/null || {
            sleep 2
            launchctl bootstrap system "$plist"
        }
        say "started $label"
    done
}

step_stop() {
    for daemon in cloudflared api ollama; do
        if loaded "$daemon"; then
            launchctl bootout "system/$LABEL_PREFIX.$daemon"
            say "stopped $LABEL_PREFIX.$daemon"
        fi
    done
}

step_status() {
    for daemon in $DAEMONS; do
        label=$LABEL_PREFIX.$daemon
        if loaded "$daemon"; then
            state=$(launchctl print "system/$label" | awk -F' = ' '/^\tstate = /{print $2}')
            printf '%-44s %s\n' "$label" "$state"
        else
            printf '%-44s not loaded\n' "$label"
        fi
    done
    printf '\nhealthz: '
    curl -fsS --max-time 5 http://127.0.0.1:8080/healthz || printf 'no answer'
    printf '\n\nTCP listeners owned by %s (all must be 127.0.0.1):\n' "$SERVICE_USER"
    lsof -nP -a -iTCP -sTCP:LISTEN -u "$SERVICE_USER" 2>/dev/null | awk 'NR > 1 {print "  " $1, $9}' || true
}

[ $# -ge 1 ] || die "usage: $0 setup|user|models|secrets|config|api|services|status|stop"
cmd=$1
shift
require_root
case $cmd in
    setup)
        step_user
        step_models
        step_secrets
        step_config
        ;;
    user) step_user ;;
    models) step_models ;;
    secrets) step_secrets ;;
    config) step_config ;;
    api) step_api "$@" ;;
    services) step_services ;;
    status) step_status ;;
    stop) step_stop ;;
    *) die "unknown step '$cmd'" ;;
esac
