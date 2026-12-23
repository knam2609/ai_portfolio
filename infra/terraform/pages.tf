# The static site. Cloudflare builds it from main on every push (docs/PLAN.md, "Supply
# chain and CI"); this needs the Cloudflare Pages GitHub app installed on the repo first.
# Preview deployments are off: no branch other than main gets a public URL.
resource "cloudflare_pages_project" "site" {
  account_id        = var.account_id
  name              = var.pages_project
  production_branch = "main"

  build_config = {
    # Pages installs web/'s dependencies itself (from package-lock.json, honouring
    # web/.npmrc, so no install scripts run). The build reads ../knowledge and
    # ../api/prompts, which are in the same checkout.
    root_dir        = "web"
    build_command   = "npm run build"
    destination_dir = "dist"
    build_caching   = false
  }

  source = {
    type = "github"
    config = {
      owner                          = var.github_owner
      repo_name                      = var.github_repo
      production_branch              = "main"
      production_deployments_enabled = true
      preview_deployment_setting     = "none"
      pr_comments_enabled            = false
    }
  }

  # fail_open only matters to Pages Functions, which this site has none of, but Cloudflare
  # refuses the project unless both environments are set to the same value. The preview
  # block exists only for that: preview deployments are off (above).
  deployment_configs = {
    preview = {
      fail_open = true
    }
    production = {
      fail_open = true
      # Public values only (web/src/site-config.ts): the build refuses a non-https API
      # URL or a Turnstile test key, and bakes both into the CSP and the widget.
      env_vars = {
        PUBLIC_API_URL = {
          type  = "plain_text"
          value = local.api_origin
        }
        PUBLIC_TURNSTILE_SITE_KEY = {
          type  = "plain_text"
          value = cloudflare_turnstile_widget.chat.sitekey
        }
        NODE_VERSION = {
          type  = "plain_text"
          value = "24"
        }
      }
    }
  }
}

resource "cloudflare_pages_domain" "site" {
  account_id   = var.account_id
  project_name = cloudflare_pages_project.site.name
  name         = var.domain
}

resource "cloudflare_dns_record" "site" {
  zone_id = local.zone_id
  name    = var.domain
  type    = "CNAME"
  content = cloudflare_pages_project.site.subdomain
  proxied = true
  ttl     = 1
  comment = "Static site on Cloudflare Pages (managed by Terraform)"
}
