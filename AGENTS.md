# AGENTS.md

Rules for anyone working in this repo, human or AI. The design is in [docs/PLAN.md](docs/PLAN.md).

## Security rules (never break these)

1. **`knowledge/` is public-only.** Everything in it may be shown to anyone, word for word, because the model can be tricked into repeating it. No phone numbers, home address, private email, grades you wouldn't publish, or anything about other people. `tools/kb_lint.py` enforces this in CI.
2. **The model gets no tools, no function calling, no file or network access, and no actions.** If a feature seems to need this, stop and redesign it.
3. **The system prompt holds no secrets.** It is published on the privacy page. The canary string in it is there to detect extraction, not to keep anything secret.
4. **Conversation history lives on the server.** The client sends only the new user message. Never accept `system` or `assistant` roles from the client.
5. **Model output is shown only with `textContent` or created DOM nodes**, never with `innerHTML`, `set:html`, or `dangerouslySetInnerHTML`. Links in output must match an allowlist of project slugs.
6. **The API and Ollama listen only on `127.0.0.1`.** The only route in from outside is the Cloudflare Tunnel.
7. **Secrets are never committed.** They live in files readable only by the `portfolio` service user (mode 0600). gitleaks runs in pre-commit and CI.
8. **Logs are redacted before they're written.** IPs are stored only as keyed hashes (HMAC), and rows are deleted after 30 days.
9. **No `unsafe` Rust** (`#![forbid(unsafe_code)]`). No `torch.load(weights_only=False)` or other unpickling of untrusted data anywhere.
10. **Every security control has a test.** If you add a control, add the test that proves it.

## Commands (filled in as each component lands)

| Component | Check | Run |
|---|---|---|
| api | `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cargo deny check` | `scripts/dev-secrets.sh` once, then `cargo run` |
| web | `npm ci && npx astro check && npm test && npm run build && npm run test:dist` | `npm run dev`, or `npm run build && npm run preview` (with the real `_headers`) |
| tools | `uv run ruff check && uv run ruff format --check && uv run pytest && uv run python tools/kb_lint.py` | `uv run python tools/build_index.py` |
| eval | `uv run python tools/chat_eval.py` (exit 0 when every launch gate passes) | Start `ollama serve` and the API (`cargo run`, dev config) first |
| infra | `make test-infra` | First time: [infra/README.md](infra/README.md). Then `make release` |
| secrets | `gitleaks git .` | |
