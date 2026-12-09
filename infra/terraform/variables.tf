variable "account_id" {
  description = "Cloudflare account ID (dashboard: Account home, then the account's menu)."
  type        = string

  validation {
    condition     = can(regex("^[0-9a-f]{32}$", var.account_id))
    error_message = "account_id is 32 lowercase hex characters."
  }
}

variable "domain" {
  description = "The site's domain, bought through Cloudflare Registrar. The API is served at api.<domain>."
  type        = string

  validation {
    condition     = can(regex("^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\\.)+[a-z]{2,63}$", var.domain))
    error_message = "domain must be a lowercase domain name such as example.dev, without a scheme or path."
  }

  validation {
    condition     = var.domain != "yourname.dev"
    error_message = "yourname.dev is the plan's placeholder: set the domain you bought."
  }
}

variable "github_owner" {
  description = "GitHub account that owns the repo Cloudflare Pages builds from."
  type        = string
  default     = "knam2609"
}

variable "github_repo" {
  description = "Repo Cloudflare Pages builds from."
  type        = string
  default     = "ai_portfolio"
}

variable "pages_project" {
  description = "Cloudflare Pages project name (also its <name>.pages.dev subdomain)."
  type        = string
  default     = "ai-portfolio"
}

variable "edge_rate_limit" {
  description = "Requests to /v1/session and /v1/chat one IP may make per 10 seconds at Cloudflare's edge before it is blocked for 10 seconds. The API's own per-IP limits are tighter; this one stops floods before they reach the Mac."
  type        = number
  default     = 20

  validation {
    condition     = var.edge_rate_limit >= 5 && var.edge_rate_limit <= 100
    error_message = "edge_rate_limit must be between 5 and 100."
  }
}
