# The only way in to the Mac: an outbound-only tunnel from cloudflared to Cloudflare.
#
# It is locally managed (config_src = "local"): its ingress rules are in
# infra/cloudflared/config.yml.in, installed on the Mac, and they send api.<domain> to
# the API on 127.0.0.1:8080 and everything else to a 404. Nothing in the Cloudflare
# dashboard routes this tunnel to other local ports.
resource "random_bytes" "tunnel_secret" {
  length = 32
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "api" {
  account_id    = var.account_id
  name          = "portfolio-api"
  config_src    = "local"
  tunnel_secret = random_bytes.tunnel_secret.base64
}

resource "cloudflare_dns_record" "api" {
  zone_id = local.zone_id
  name    = local.api_host
  type    = "CNAME"
  content = "${cloudflare_zero_trust_tunnel_cloudflared.api.id}.cfargotunnel.com"
  proxied = true
  ttl     = 1
  comment = "Chat API through the Cloudflare Tunnel (managed by Terraform)"
}
