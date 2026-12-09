terraform {
  # 1.7+ for mock providers in `terraform test`.
  required_version = ">= 1.7"

  required_providers {
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "~> 5.30"
    }
    random = {
      source  = "hashicorp/random"
      version = "~> 3.9"
    }
  }
}

# The token comes from the CLOUDFLARE_API_TOKEN environment variable, never from a file
# in the repo. infra/README.md lists the permissions it needs.
provider "cloudflare" {}
