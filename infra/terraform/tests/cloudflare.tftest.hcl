# The security controls in this configuration, checked without touching Cloudflare
# (AGENTS.md rule 10). Mock providers stand in for the real ones, so `terraform test`
# needs no token and runs in CI.

mock_provider "cloudflare" {
  mock_data "cloudflare_zone" {
    defaults = {
      id = "023e105f4ecef8ad9ca31a8372d0c353"
    }
  }
  mock_resource "cloudflare_pages_project" {
    defaults = {
      subdomain = "ai-portfolio.pages.dev"
    }
  }
  mock_resource "cloudflare_zero_trust_tunnel_cloudflared" {
    defaults = {
      id = "c1744f8b-faa1-48a4-9e5c-02ac921467fa"
    }
  }
  mock_resource "cloudflare_turnstile_widget" {
    defaults = {
      sitekey = "0x4AAAAAAAmockmocksitekey"
      secret  = "0x4AAAAAAAmockmocksecret"
    }
  }
}

mock_provider "random" {}

variables {
  account_id = "0123456789abcdef0123456789abcdef"
  domain     = "example.dev"
}

run "edge_controls" {
  command = apply

  assert {
    condition     = cloudflare_zone_setting.site["min_tls_version"].value == "1.2"
    error_message = "TLS below 1.2 is allowed"
  }
  assert {
    condition     = cloudflare_zone_setting.site["always_use_https"].value == "on"
    error_message = "plain http is not redirected"
  }
  assert {
    condition     = cloudflare_zone_setting.site["ssl"].value == "strict"
    error_message = "Cloudflare does not check the origin certificate"
  }
  assert {
    condition     = cloudflare_bot_management.site.fight_mode == false
    error_message = "Bot Fight Mode must stay off (it breaks the chat and sets a cookie)"
  }
  assert {
    condition     = cloudflare_zone_dnssec.site.status == "active"
    error_message = "DNSSEC is off"
  }
  assert {
    condition     = cloudflare_dns_record.spf.content == "\"v=spf1 -all\"" && strcontains(cloudflare_dns_record.dmarc.content, "p=reject")
    error_message = "the domain does not refuse spoofed mail"
  }
}

run "rate_limit_covers_every_chat_endpoint" {
  command = apply

  assert {
    condition     = length(cloudflare_ruleset.rate_limit.rules) == 1
    error_message = "the free plan allows exactly one rate limiting rule"
  }
  assert {
    condition = alltrue([
      for path in ["/v1/session", "/v1/chat"] :
      strcontains(cloudflare_ruleset.rate_limit.rules[0].expression, "\"${path}\"")
    ])
    error_message = "an API endpoint is not rate limited at the edge"
  }
  assert {
    condition     = cloudflare_ruleset.rate_limit.rules[0].action == "block" && cloudflare_ruleset.rate_limit.rules[0].enabled
    error_message = "the rate limit rule does not block"
  }
  assert {
    condition     = contains(cloudflare_ruleset.rate_limit.rules[0].ratelimit.characteristics, "ip.src")
    error_message = "the rate limit is not counted per IP"
  }
  assert {
    condition     = cloudflare_ruleset.rate_limit.rules[0].ratelimit.requests_per_period <= 100
    error_message = "the edge rate limit is too loose"
  }
}

run "tunnel_is_local_and_only_serves_the_api" {
  command = apply

  assert {
    condition     = cloudflare_zero_trust_tunnel_cloudflared.api.config_src == "local"
    error_message = "the tunnel's routes must be set on the Mac, not in the dashboard"
  }
  assert {
    condition     = cloudflare_dns_record.api.name == "api.example.dev" && cloudflare_dns_record.api.content == "${cloudflare_zero_trust_tunnel_cloudflared.api.id}.cfargotunnel.com"
    error_message = "api.<domain> does not point at the tunnel"
  }
  assert {
    condition     = cloudflare_dns_record.api.proxied && cloudflare_dns_record.site.proxied
    error_message = "a record bypasses Cloudflare's proxy"
  }
  assert {
    condition     = jsondecode(output.tunnel_credentials).TunnelID == cloudflare_zero_trust_tunnel_cloudflared.api.id
    error_message = "the credentials file names the wrong tunnel"
  }
}

run "site_and_turnstile" {
  command = apply

  assert {
    condition     = cloudflare_pages_project.site.source.config.preview_deployment_setting == "none"
    error_message = "preview deployments would publish unreviewed branches"
  }
  assert {
    condition     = cloudflare_pages_project.site.deployment_configs.preview.fail_open == cloudflare_pages_project.site.deployment_configs.production.fail_open
    error_message = "Cloudflare refuses a project whose fail_open differs between production and preview"
  }
  assert {
    condition     = cloudflare_pages_project.site.deployment_configs.production.env_vars["PUBLIC_API_URL"].value == "https://api.example.dev"
    error_message = "the site is built against the wrong API"
  }
  assert {
    condition     = cloudflare_pages_project.site.deployment_configs.production.env_vars["PUBLIC_TURNSTILE_SITE_KEY"].value == cloudflare_turnstile_widget.chat.sitekey
    error_message = "the site is built with the wrong Turnstile site key"
  }
  assert {
    condition = alltrue([
      for name, v in cloudflare_pages_project.site.deployment_configs.production.env_vars :
      v.type == "plain_text"
    ])
    error_message = "the build needs no secrets: every variable is public"
  }
  assert {
    condition     = cloudflare_turnstile_widget.chat.domains == tolist(["example.dev"])
    error_message = "Turnstile works on domains other than the site"
  }
  assert {
    condition     = cloudflare_dns_record.site.content == "ai-portfolio.pages.dev"
    error_message = "the domain does not point at the Pages project"
  }
}

run "placeholder_domain_is_refused" {
  command = plan

  variables {
    domain = "yourname.dev"
  }

  expect_failures = [var.domain]
}

run "domain_with_scheme_is_refused" {
  command = plan

  variables {
    domain = "https://example.dev"
  }

  expect_failures = [var.domain]
}
