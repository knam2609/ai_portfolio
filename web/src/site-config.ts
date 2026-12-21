/**
 * Build-time settings for the site, read from the environment when `astro build` runs.
 *
 * - `PUBLIC_API_URL`: the chat API's origin (default: the local API on 127.0.0.1:8080).
 * - `PUBLIC_TURNSTILE_SITE_KEY`: the Turnstile widget's site key (default: Cloudflare's
 *   always-pass test key, which the local API accepts with `allow_test_keys = true`).
 *
 * Like the API's config, a non-loopback API URL makes this a production build, and a
 * production build refuses the development shortcuts: it needs https and a real site key.
 * The CSP's `connect-src` is built from the same value (integrations/headers.ts), so the
 * two can't drift apart. A production API must also be `api.` on the site's own domain
 * (SITE_ORIGIN): Terraform sets the API URL from infra/terraform/terraform.tfvars, so a
 * domain changed there and not here fails the build instead of shipping wrong links.
 *
 * Nothing here is secret: the site key and the API URL are public by design.
 */

/** The site's own origin: canonical and og:url links (astro.config.ts `site`). */
export const SITE_ORIGIN = 'https://knam.dev';

/** Cloudflare's always-pass test site key (pairs with the API's test secret). */
export const TEST_SITE_KEY = '1x00000000000000000000AA';
/** Every Turnstile test site key starts with a digit and then "x0000". */
const TEST_KEY_PATTERN = /^[0-9]x0000/;

const LOOPBACK_HOSTS = new Set(['127.0.0.1', 'localhost', '[::1]']);

export interface SiteConfig {
  /** The API origin, without a trailing slash, e.g. `https://api.knam.dev`. */
  apiOrigin: string;
  turnstileSiteKey: string;
  /** True when the API is not on this machine. */
  production: boolean;
  github: string;
  linkedin: string;
}

export class SiteConfigError extends Error {}

export function loadSiteConfig(env: Record<string, string | undefined>): SiteConfig {
  const rawApi = env.PUBLIC_API_URL?.trim() || 'http://127.0.0.1:8080';
  let api: URL;
  try {
    api = new URL(rawApi);
  } catch {
    throw new SiteConfigError(`PUBLIC_API_URL is not a URL: ${rawApi}`);
  }
  if (api.protocol !== 'https:' && api.protocol !== 'http:') {
    throw new SiteConfigError(`PUBLIC_API_URL must be http(s): ${rawApi}`);
  }
  if (api.username || api.password || api.search || api.hash || api.pathname !== '/') {
    throw new SiteConfigError(
      `PUBLIC_API_URL must be a bare origin such as https://api.example.dev: ${rawApi}`,
    );
  }
  const production = !LOOPBACK_HOSTS.has(api.hostname);
  if (production && api.protocol !== 'https:') {
    throw new SiteConfigError(`a production API URL must use https: ${rawApi}`);
  }
  const siteApi = `https://api.${new URL(SITE_ORIGIN).hostname}`;
  if (production && api.origin !== siteApi) {
    throw new SiteConfigError(
      `a production API must be ${siteApi} (the site is ${SITE_ORIGIN}): ${rawApi}`,
    );
  }

  const turnstileSiteKey = env.PUBLIC_TURNSTILE_SITE_KEY?.trim() || TEST_SITE_KEY;
  if (!/^[0-9A-Za-z_-]{10,64}$/.test(turnstileSiteKey)) {
    throw new SiteConfigError('PUBLIC_TURNSTILE_SITE_KEY does not look like a site key');
  }
  if (production && TEST_KEY_PATTERN.test(turnstileSiteKey)) {
    throw new SiteConfigError(
      'a production build needs a real Turnstile site key, not a test key',
    );
  }

  return {
    apiOrigin: api.origin,
    turnstileSiteKey,
    production,
    github: 'https://github.com/knam2609',
    linkedin: 'https://www.linkedin.com/in/khanh-nam-nguyen-53185b2b0/',
  };
}

export const siteConfig = loadSiteConfig(process.env);
