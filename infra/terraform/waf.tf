# Edge rate limit on the chat API, before anything reaches the Mac (docs/PLAN.md,
# OWASP LLM10). The free plan allows one rule, matching on the URL path only, counted
# per IP over 10 seconds and blocking for 10 seconds. The pages site has no /v1/ paths,
# so matching the path alone is enough.
resource "cloudflare_ruleset" "rate_limit" {
  zone_id = local.zone_id
  name    = "Chat API rate limit"
  kind    = "zone"
  phase   = "http_ratelimit"

  rules = [{
    ref         = "chat_api_per_ip"
    description = "Block an IP for 10 s after ${var.edge_rate_limit} requests to /v1/ in 10 s"
    expression  = "(http.request.uri.path in {\"/v1/session\" \"/v1/chat\"})"
    action      = "block"
    enabled     = true
    ratelimit = {
      characteristics     = ["cf.colo.id", "ip.src"]
      period              = 10
      requests_per_period = var.edge_rate_limit
      mitigation_timeout  = 10
    }
  }]
}
