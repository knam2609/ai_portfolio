# The zone already exists: Cloudflare Registrar creates it when the domain is bought.
data "cloudflare_zone" "site" {
  filter = {
    name = var.domain
    account = {
      id = var.account_id
    }
  }
}

locals {
  zone_id    = data.cloudflare_zone.site.id
  api_host   = "api.${var.domain}"
  api_origin = "https://api.${var.domain}"
}

# TLS 1.2 or newer, https only, and Cloudflare checks the origin's certificate.
locals {
  zone_settings = {
    min_tls_version  = "1.2"
    always_use_https = "on"
    ssl              = "strict"
  }
}

resource "cloudflare_zone_setting" "site" {
  for_each   = local.zone_settings
  zone_id    = local.zone_id
  setting_id = each.key
  value      = each.value
}

# Bot Fight Mode stays off (decided 2026-12-09). On the free plan no rule can exempt the
# API from it, its challenges can break the chat's fetch() calls for real visitors, and
# its __cf_bm cookie would contradict the privacy page. Turnstile, the edge rate limit
# (waf.tf) and the API's own limits cover bots instead.
resource "cloudflare_bot_management" "site" {
  zone_id    = local.zone_id
  fight_mode = false
}

# Signed DNS. Cloudflare Registrar publishes the DS record itself.
resource "cloudflare_zone_dnssec" "site" {
  zone_id = local.zone_id
  status  = "active"
}

# The domain sends no email: say so, so nobody can send mail that passes as from it.
# Change these first if you ever turn on Email Routing.
resource "cloudflare_dns_record" "spf" {
  zone_id = local.zone_id
  name    = var.domain
  type    = "TXT"
  content = "\"v=spf1 -all\""
  ttl     = 1
  comment = "No host may send mail for this domain (managed by Terraform)"
}

resource "cloudflare_dns_record" "dmarc" {
  zone_id = local.zone_id
  name    = "_dmarc.${var.domain}"
  type    = "TXT"
  content = "\"v=DMARC1; p=reject; sp=reject; adkim=s; aspf=s\""
  ttl     = 1
  comment = "Reject mail claiming to be from this domain (managed by Terraform)"
}
