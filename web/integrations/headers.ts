/**
 * Writes `dist/_headers`, the security headers Cloudflare Pages sends with every page
 * (docs/PLAN.md, "_headers").
 *
 * The file is generated rather than kept in public/ so the CSP's `connect-src` comes from
 * the same setting the chat widget uses (site-config.ts): they can't drift apart, and
 * tests/dist checks the built file against the config.
 */
import { writeFile } from 'node:fs/promises';

import type { AstroIntegration } from 'astro';

import type { SiteConfig } from '../src/site-config.ts';

/** Turnstile's script and iframe come from here (and nothing else third-party does). */
export const TURNSTILE_ORIGIN = 'https://challenges.cloudflare.com';

export function contentSecurityPolicy(config: SiteConfig): string {
  const directives = [
    "default-src 'none'",
    `script-src 'self' ${TURNSTILE_ORIGIN}`,
    `frame-src ${TURNSTILE_ORIGIN}`,
    `connect-src ${config.apiOrigin}`,
    "style-src 'self'",
    "img-src 'self' data:",
    "font-src 'self'",
    "base-uri 'none'",
    "form-action 'none'",
    "frame-ancestors 'none'",
  ];
  if (config.production) {
    directives.push('upgrade-insecure-requests');
  }
  return directives.join('; ');
}

/** Every powerful feature, denied. The site needs none of them. */
const PERMISSIONS_POLICY = [
  'accelerometer',
  'autoplay',
  'bluetooth',
  'browsing-topics',
  'camera',
  'display-capture',
  'encrypted-media',
  'fullscreen',
  'geolocation',
  'gyroscope',
  'hid',
  'idle-detection',
  'magnetometer',
  'microphone',
  'midi',
  'payment',
  'picture-in-picture',
  'publickey-credentials-get',
  'screen-wake-lock',
  'serial',
  'usb',
  'xr-spatial-tracking',
]
  .map((feature) => `${feature}=()`)
  .join(', ');

export function securityHeaders(config: SiteConfig): [string, string][] {
  return [
    ['Content-Security-Policy', contentSecurityPolicy(config)],
    ['Strict-Transport-Security', 'max-age=63072000; includeSubDomains; preload'],
    ['X-Content-Type-Options', 'nosniff'],
    ['X-Frame-Options', 'DENY'],
    ['Referrer-Policy', 'strict-origin-when-cross-origin'],
    ['Permissions-Policy', PERMISSIONS_POLICY],
    ['Cross-Origin-Opener-Policy', 'same-origin'],
    ['Cross-Origin-Resource-Policy', 'same-origin'],
  ];
}

/** The `_headers` file: security headers on every path, long caching for hashed assets. */
export function headersFile(config: SiteConfig): string {
  const lines = ['/*'];
  for (const [name, value] of securityHeaders(config)) {
    lines.push(`  ${name}: ${value}`);
  }
  lines.push('', '/_astro/*', '  Cache-Control: public, max-age=31536000, immutable', '');
  return lines.join('\n');
}

export function securityHeadersIntegration(config: SiteConfig): AstroIntegration {
  return {
    name: 'portfolio:security-headers',
    hooks: {
      'astro:build:done': async ({ dir, logger }) => {
        await writeFile(new URL('_headers', dir), headersFile(config));
        logger.info(`wrote _headers (connect-src ${config.apiOrigin})`);
      },
    },
  };
}
