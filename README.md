# ai_portfolio

My portfolio site, with a chatbot that answers employers' questions about my skills and projects. The chatbot runs on a **local model** on my own computer, and nothing is sent to a third-party AI API.

> Status: **Phase 3, API security.** The knowledge base (Phase 1) and the API core (Phase 2) are done. The API now has Turnstile-gated sessions with signed tokens, rate and concurrency limits, input and output guards, CORS and security headers, and a redacted audit log. The site is Phase 4. See [docs/PLAN.md](docs/PLAN.md) for the full design and build phases.

## Architecture

```
Browser ──> yourname.dev            static Astro site on Cloudflare Pages (strict CSP)
        └─> api.yourname.dev        Cloudflare edge (WAF, rate limiting, Turnstile)
                 │ Cloudflare Tunnel (outbound-only, no open ports)
                 ▼
            Rust/Axum chat API  ──>  Ollama (gemma4:12b + nomic-embed-text), both on 127.0.0.1
```

**Security principle:** the model only ever sees public information, and it has no tools or actions. Every layer assumes the one in front of it can fail. Each OWASP LLM Top 10 risk is mapped to the control that covers it in [docs/PLAN.md](docs/PLAN.md#owasp-llm-top-10-2025-where-each-risk-is-covered).

## Layout

| Path | What | Stack |
|---|---|---|
| `knowledge/` | The only source of facts for both the site and the bot (public-only markdown) | Markdown |
| `api/` | Chat API, the only service the internet can reach | Rust, Axum |
| `web/` | Portfolio site and chat widget | Astro, TypeScript |
| `tools/` | Knowledge-base lint, index build, red-team eval | Python, uv |
| `infra/` | Cloudflare (Terraform), tunnel config, launchd services | |

## Prerequisites

- [Ollama](https://ollama.com) with `gemma4:12b` and `nomic-embed-text` pulled
- Rust stable via `rustup` (Homebrew's rustup is keg-only: put `/opt/homebrew/opt/rustup/bin` on your `PATH`), plus [cargo-deny](https://github.com/EmbarkStudios/cargo-deny)
- Node LTS (26 or newer)
- [uv](https://docs.astral.sh/uv/)
- [pre-commit](https://pre-commit.com) and [gitleaks](https://github.com/gitleaks/gitleaks)

## Run the API locally

```sh
OLLAMA_HOST=127.0.0.1:11434 ollama serve          # in another terminal
uv run python tools/build_index.py                # knowledge/ -> knowledge/dist/index.json
api/scripts/dev-secrets.sh                        # api/secrets/: Turnstile TEST secret + IP-hash key (0600)
cd api && cargo run                               # reads api/config/dev.toml, listens on 127.0.0.1:8080
```

The API refuses to start if an installed model's digest differs from the one pinned in `api/config/dev.toml`, if the index fails its sha256 check, or if a secret file can be read by anyone but its owner. Then try it. In development the Turnstile check uses Cloudflare's always-pass test keys, whose widget token is `XXXX.DUMMY.TOKEN.XXXX`:

```sh
TOKEN=$(curl -s -X POST localhost:8080/v1/session -H 'content-type: application/json' \
     -d '{"turnstile": "XXXX.DUMMY.TOKEN.XXXX"}' | jq -r .token)
curl -N localhost:8080/v1/chat -H "Authorization: Bearer $TOKEN" \
     -H 'content-type: application/json' -d '{"message": "What is GridCast?"}'
```

The stream sends `delta` events, then `sources` and `done`. If the output guard stops an answer it sends `replace` with a fallback text instead. Redacted transcripts go to `api/data/audit.sqlite` (gitignored) and are deleted after 30 days.

The system prompt the model gets is [`api/prompts/system.txt`](api/prompts/system.txt). It is public on purpose (AGENTS.md rule 3).
