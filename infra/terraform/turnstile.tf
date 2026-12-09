# The human check that runs when a visitor opens the chat. The site key is public (it is
# in the built site); the secret goes to the Mac only (infra/macos/install.sh secrets).
resource "cloudflare_turnstile_widget" "chat" {
  account_id = var.account_id
  name       = "portfolio-chat"
  domains    = [var.domain]
  mode       = "managed"
  region     = "world"
}
