# Infrastructure

How the site and the chat API go live (docs/PLAN.md, Phase 5). Cloudflare is set up with Terraform. The Mac runs three daemons as an unprivileged `portfolio` user. The internet reaches the Mac only through an outbound Cloudflare Tunnel.

```
Browser ──> <domain>        Cloudflare Pages (static site, built from main)
        └─> api.<domain>    Cloudflare edge: TLS 1.2+, rate limit on /v1/*, Turnstile
                 │ Cloudflare Tunnel (outbound from the Mac, no open ports)
                 ▼
            cloudflared ──> 127.0.0.1:8080 portfolio-api ──> 127.0.0.1:11435 Ollama
            (all three run as `portfolio`, started by launchd)
```

| Path | What |
|---|---|
| `terraform/` | Cloudflare: zone settings, DNSSEC, Pages project and domain, tunnel, Turnstile widget, edge rate limit, DNS. `terraform test` checks the security settings with mock providers. |
| `cloudflared/config.yml.in` | The tunnel's ingress rules: `api.<domain>` to the API, everything else to a 404. Kept on the Mac, not in the Cloudflare dashboard. |
| `launchd/*.plist` | The three daemons: Ollama, the API and cloudflared, each `UserName=portfolio`. |
| `macos/install.sh` | Creates the user, copies the models, installs secrets, config and daemons. Run with `sudo`. |
| `macos/harden.sh` | Checks FileVault, firewall, sleep, updates and listening ports. `apply` fixes what a script can fix. |
| `../api/config/prod.toml.in` | The API's production config (the domain is filled in at install). |
| `../Makefile` | `make release` tests, builds and installs a new API version. |

Where things go on the Mac:

| Path | Owner | What |
|---|---|---|
| `/usr/local/ai-portfolio/bin/portfolio-api` | root | the API binary |
| `/usr/local/ai-portfolio/etc/{api.toml,cloudflared.yml}` | root | rendered config |
| `/usr/local/ai-portfolio/share/index.json{,.sha256}` | root | the retrieval index |
| `/Users/portfolio/models/` | root | a copy of the two pinned models (APFS clones, so no extra disk), read-only to the service |
| `/Users/portfolio/secrets/` (root:portfolio 0750) | files: portfolio, 0600 | `turnstile_secret`, `tunnel.json`, `ip_hash_key`, `private_terms.txt` |
| `/Users/portfolio/logs/` (root:portfolio 0750) | files: portfolio, 0600 | daemon output |
| `/Users/portfolio/data/audit.sqlite` | portfolio | redacted transcripts, kept 30 days |
| `/Users/portfolio/.ollama/` | portfolio | Ollama's own key |
| `/Library/LaunchDaemons/io.github.knam2609.portfolio.*.plist` | root | the daemons |

The service can read its code, config and models but can't change them. Only the service and root can read its secrets. The service owns only `data/` and `.ollama/`, and `install.sh` never writes inside them: a directory the service owns is one it could fill with symlinks, which would turn the next root install into a write anywhere on the disk.

## Going live (once)

### 1. Things only you can do

1. **Buy the domain** in the Cloudflare dashboard: Domain Registration, then Register Domains. This creates the zone too. Nothing in this repo buys anything. (Done: `knam.dev`.)
2. **Install cloudflared**: `brew install cloudflared` (Ollama and Terraform are already installed).
3. **Let Cloudflare Pages read the repo.** In the dashboard, go to Workers & Pages, Create, Pages, Connect to Git. Install the Cloudflare GitHub app for `knam2609/ai_portfolio` only ("Only select repositories"), then leave the wizard: Terraform creates the project.
4. **Create an API token** for Terraform: My Profile, API Tokens, Create Custom Token. Give it:
   - Account: Cloudflare Pages Edit, Cloudflare Tunnel Edit, Turnstile Edit
   - Zone (only this domain): Zone Read, DNS Edit, Zone Settings Edit, Zone WAF Edit, Bot Management Edit

   Store it in the login keychain, not in a file or your shell history:
   ```sh
   security add-generic-password -s cloudflare-terraform -a "$USER" -w   # prompts for the token
   ```

### 2. Cloudflare (Terraform)

```sh
cd infra/terraform
cp terraform.tfvars.example terraform.tfvars    # set account_id and domain
export CLOUDFLARE_API_TOKEN="$(security find-generic-password -s cloudflare-terraform -w)"
terraform init
terraform plan                                  # read it: it should only create things
terraform apply
chmod 600 terraform.tfstate*
```

`terraform.tfstate` holds the tunnel secret and the Turnstile secret. It is gitignored. Keep it mode 0600 on this (FileVault) disk, and back it up only somewhere encrypted. The domain is set only in `terraform.tfvars`. Everything else (the Pages build variables, the API config, the tunnel config) gets it from Terraform's outputs.

If `apply` fails with an authorization error, the token is missing the permission for that resource type. Add it and run `apply` again.

### 3. The Mac

```sh
ollama serve                              # your development Ollama, if not running: make release embeds with it
sudo infra/macos/install.sh setup         # user `portfolio`, model copy, secrets, config
make release                              # tests, builds and installs the API and the index
sudo infra/macos/install.sh services      # starts Ollama (11435), the API (8080) and cloudflared
sudo infra/macos/install.sh status        # all three running, healthz answers, listeners on 127.0.0.1 only
sudo infra/macos/harden.sh apply          # firewall + stealth mode, no sleep on mains power, auto updates
```

The site goes live on the first push to `main` after the Pages project exists. You can also click Retry deployment on the project in the dashboard.

### 4. Check it

- `curl https://api.<domain>/healthz` returns `{"ok":true,"model_ready":true}`.
- The site loads, and the chat answers with sources. Turnstile runs only when the chat opens.
- `OLLAMA_HOST=127.0.0.1:11435 ollama ps`, after one question, shows the model on the GPU. If it says CPU, the daemon can't use the GPU, and answers will be too slow: fix how Ollama runs before going live.
- `curl http://127.0.0.1:11435/api/tags` lists both models. The service's model store is read-only on purpose: if an Ollama update needs to write there, this returns the error (Ollama doesn't log it) and the API won't start. Check it after every `brew upgrade ollama`. (0.40 needs a `manifests-v2` folder, which `install.sh models` creates.)
- `infra/macos/harden.sh` reports nothing to fix.
- `sudo infra/macos/install.sh stop`: the site switches to its offline FAQ. `sudo infra/macos/install.sh services` brings it back.
- Phase 6 adds the external checks: Observatory and securityheaders.com for both hosts, a port scan of the home IP, and the red-team and golden-QA suites against the live API.

## Day to day

| Task | How |
|---|---|
| Ship an API change or a knowledge base change | `make release` (the site rebuilds by itself on push to `main`) |
| Change limits, timeouts or models | Edit `api/config/dev.toml` and `api/config/prod.toml.in` together (a test fails if they disagree where they shouldn't), then `make release` |
| Change the pinned model | Pull it, update both digests, `sudo infra/macos/install.sh models`, then `make release` |
| Update Ollama or cloudflared | `brew upgrade ollama cloudflared`, then `sudo infra/macos/install.sh services` |
| Change the denylist | Edit `private_terms.txt`, then `sudo infra/macos/install.sh secrets` and `make release` (and update the `KB_PRIVATE_TERMS` GitHub secret) |
| Take the chat offline | `sudo infra/macos/install.sh stop` (the site shows its FAQ) |
| Read the logs | `sudo tail -f /Users/portfolio/logs/api.log` |

The logs hold no visitor content. The API logs the method, the route that matched and the status, and the request counts and refusals. Ollama logs request lines from 127.0.0.1. Visitors' questions go only to the redacted audit log (`audit.sqlite`), which deletes rows after 30 days. The `.log` files are not rotated. If they grow, empty one in place: `sudo sh -c ': > /Users/portfolio/logs/ollama.log'`.

### Rotating secrets

- **Turnstile:** `terraform apply -replace=cloudflare_turnstile_widget.chat`, then `sudo infra/macos/install.sh secrets`, then `make release`. The site key changes too, so redeploy the site (push to `main` or retry the deployment).
- **Tunnel:** `terraform apply -replace=random_bytes.tunnel_secret`, then `sudo infra/macos/install.sh secrets config services`.
- **IP-hash key:** `sudo rm /Users/portfolio/secrets/ip_hash_key`, `sudo infra/macos/install.sh secrets`, then `make release` to restart the API. Old and new hashes can no longer be linked.

## Known limits

- With FileVault on, the Mac waits at the login screen after a power cut or a crash, and the site shows its FAQ until you log in. After a macOS update restarts the Mac, check that the chat is back.
- A closed laptop lid sleeps the Mac (unless an external display is attached), and so does unplugging it.
- All three daemons share one user, so a bug in one could read the others' secrets. They are still separated from your account and from root.
