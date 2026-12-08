#!/bin/sh
# Create the secret files config/dev.toml expects, for local development only.
#
#   api/secrets/turnstile_secret  Cloudflare's always-pass Turnstile TEST secret. It is
#                                 public (Cloudflare documents it) and only works with
#                                 the test site key; a production config refuses it.
#   api/secrets/ip_hash_key       A fresh random key for hashing addresses in the audit log.
#
# api/secrets/ is gitignored, and both files are mode 0600 (the API refuses anything
# looser). Existing files are left alone. Production secrets are made on the Mac as the
# `portfolio` user (docs/PLAN.md, "Infra"), never with this script.
set -eu

dir="$(cd "$(dirname "$0")/.." && pwd)/secrets"
umask 077
mkdir -p "$dir"
chmod 700 "$dir"

if [ ! -e "$dir/turnstile_secret" ]; then
    printf '%s\n' 1x0000000000000000000000000000000AA > "$dir/turnstile_secret"
    echo "wrote $dir/turnstile_secret (Cloudflare test secret)"
fi
if [ ! -e "$dir/ip_hash_key" ]; then
    openssl rand -hex 32 > "$dir/ip_hash_key"
    echo "wrote $dir/ip_hash_key (random)"
fi
chmod 600 "$dir/turnstile_secret" "$dir/ip_hash_key"
