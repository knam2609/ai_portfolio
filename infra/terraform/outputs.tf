# infra/macos/install.sh reads these with `terraform output`. Sensitive outputs are shown
# only with -raw or -json, and live in terraform.tfstate, which is gitignored and must
# stay mode 0600 (infra/README.md).

output "domain" {
  value = var.domain
}

output "api_origin" {
  value = local.api_origin
}

output "pages_url" {
  value = "https://${cloudflare_pages_project.site.subdomain}"
}

output "tunnel_id" {
  value = cloudflare_zero_trust_tunnel_cloudflared.api.id
}

# The credentials file cloudflared reads for a locally managed tunnel.
output "tunnel_credentials" {
  value = jsonencode({
    AccountTag   = var.account_id
    TunnelID     = cloudflare_zero_trust_tunnel_cloudflared.api.id
    TunnelSecret = random_bytes.tunnel_secret.base64
  })
  sensitive = true
}

output "turnstile_sitekey" {
  value = cloudflare_turnstile_widget.chat.sitekey
}

output "turnstile_secret" {
  value     = cloudflare_turnstile_widget.chat.secret
  sensitive = true
}
