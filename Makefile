# The API runs on this Mac, so CI doesn't deploy it (docs/PLAN.md, "Supply chain and
# CI"). `make release` tests and builds it, lints the knowledge base and rebuilds the
# retrieval index (build_index.py runs kb_lint first), then installs both, renders the
# production config and restarts the API daemon. It asks for your password once, for
# infra/macos/install.sh. First-time setup is in infra/README.md.
#
# Needs: the development Ollama running (`ollama serve`, on 127.0.0.1:11434) to embed the
# index, Terraform state in infra/terraform, and private_terms.txt at the repo root.

# Homebrew's rustup is keg-only, so cargo may not be on PATH.
export PATH := $(HOME)/.cargo/bin:/opt/homebrew/opt/rustup/bin:$(PATH)

BINARY := api/target/release/portfolio-api
INDEX := knowledge/dist/index.json

.PHONY: release test-infra

release:
	cd api && cargo test --locked && cargo build --release --locked
	uv run python tools/build_index.py --require-denylist
	sudo infra/macos/install.sh api $(BINARY) $(INDEX)

# The infra checks CI runs (needs terraform and shellcheck).
test-infra:
	terraform -chdir=infra/terraform fmt -check -recursive
	terraform -chdir=infra/terraform init -backend=false -input=false >/dev/null
	terraform -chdir=infra/terraform validate
	terraform -chdir=infra/terraform test
	shellcheck -s sh infra/macos/*.sh api/scripts/*.sh
	uv run pytest tools/tests/test_infra.py
