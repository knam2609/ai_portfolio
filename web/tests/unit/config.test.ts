import { describe, expect, it } from 'vitest';

import { contentSecurityPolicy, headersFile } from '../../integrations/headers.ts';
import { loadSiteConfig, SITE_ORIGIN, SiteConfigError, TEST_SITE_KEY } from '../../src/site-config.ts';

const REAL_KEY = '0x4AAAAAAABkMYinukE8nzYS';

describe('site config', () => {
  it('defaults to the local API and the always-pass test key', () => {
    const config = loadSiteConfig({});
    expect(config.apiOrigin).toBe('http://127.0.0.1:8080');
    expect(config.turnstileSiteKey).toBe(TEST_SITE_KEY);
    expect(config.production).toBe(false);
  });

  it('accepts a production API over https with a real site key', () => {
    const config = loadSiteConfig({
      PUBLIC_API_URL: 'https://api.knam.dev/',
      PUBLIC_TURNSTILE_SITE_KEY: REAL_KEY,
    });
    expect(config.apiOrigin).toBe('https://api.knam.dev');
    expect(config.production).toBe(true);
  });

  it('refuses plain http for a non-local API', () => {
    expect(() =>
      loadSiteConfig({ PUBLIC_API_URL: 'http://api.knam.dev', PUBLIC_TURNSTILE_SITE_KEY: REAL_KEY }),
    ).toThrow(SiteConfigError);
  });

  it('refuses Turnstile test keys in production', () => {
    for (const key of [TEST_SITE_KEY, '2x00000000000000000000AB', '3x00000000000000000000FF']) {
      expect(() =>
        loadSiteConfig({ PUBLIC_API_URL: 'https://api.knam.dev', PUBLIC_TURNSTILE_SITE_KEY: key }),
      ).toThrow(/test key/);
    }
  });

  it('refuses a production API that is not api. on the site domain', () => {
    expect(SITE_ORIGIN).toBe('https://knam.dev');
    for (const url of [
      'https://api.example.dev',
      'https://knam.dev',
      'https://www.knam.dev',
      'https://api.knam.dev.evil.example',
      'https://api.knam.dev:8443',
      'https://xapi.knam.dev',
    ]) {
      expect(() => loadSiteConfig({ PUBLIC_API_URL: url, PUBLIC_TURNSTILE_SITE_KEY: REAL_KEY }), url).toThrow(
        /production API must be https:\/\/api\.knam\.dev/,
      );
    }
  });

  it('accepts only a bare http(s) origin', () => {
    for (const url of [
      'https://api.knam.dev/v1',
      'https://api.knam.dev/?x=1',
      'https://api.knam.dev/#x',
      'https://user:pass@api.knam.dev',
      'javascript:alert(1)',
      'ftp://api.knam.dev',
      'not a url',
    ]) {
      expect(() => loadSiteConfig({ PUBLIC_API_URL: url, PUBLIC_TURNSTILE_SITE_KEY: REAL_KEY })).toThrow(
        SiteConfigError,
      );
    }
  });

  it('rejects a malformed site key', () => {
    expect(() => loadSiteConfig({ PUBLIC_TURNSTILE_SITE_KEY: 'x" onload="alert(1)' })).toThrow(
      SiteConfigError,
    );
  });
});

describe('security headers', () => {
  const local = loadSiteConfig({});
  const prod = loadSiteConfig({
    PUBLIC_API_URL: 'https://api.knam.dev',
    PUBLIC_TURNSTILE_SITE_KEY: REAL_KEY,
  });

  const directives = (csp: string) =>
    new Map(
      csp.split(';').map((d) => {
        const [name = '', ...values] = d.trim().split(/\s+/);
        return [name, values.join(' ')];
      }),
    );

  it('locks connect-src to the configured API and nothing else', () => {
    expect(directives(contentSecurityPolicy(local)).get('connect-src')).toBe('http://127.0.0.1:8080');
    expect(directives(contentSecurityPolicy(prod)).get('connect-src')).toBe('https://api.knam.dev');
  });

  it('is strict: no inline code, no wildcards, no framing', () => {
    for (const config of [local, prod]) {
      const csp = contentSecurityPolicy(config);
      const d = directives(csp);
      expect(csp).not.toMatch(/unsafe-|\*|'strict-dynamic'|https?:\s|http:\/\/(?!127\.0\.0\.1:8080)/);
      expect(d.get('default-src')).toBe("'none'");
      expect(d.get('script-src')).toBe("'self' https://challenges.cloudflare.com");
      expect(d.get('frame-src')).toBe('https://challenges.cloudflare.com');
      expect(d.get('style-src')).toBe("'self'");
      expect(d.get('img-src')).toBe("'self' data:");
      expect(d.get('base-uri')).toBe("'none'");
      expect(d.get('form-action')).toBe("'none'");
      expect(d.get('frame-ancestors')).toBe("'none'");
    }
  });

  it('upgrades insecure requests only in production', () => {
    expect(contentSecurityPolicy(prod)).toContain('upgrade-insecure-requests');
    expect(contentSecurityPolicy(local)).not.toContain('upgrade-insecure-requests');
  });

  it('writes every header for every path', () => {
    const file = headersFile(prod);
    expect(file.startsWith('/*\n')).toBe(true);
    for (const header of [
      'Content-Security-Policy: ',
      'Strict-Transport-Security: max-age=63072000; includeSubDomains; preload',
      'X-Content-Type-Options: nosniff',
      'X-Frame-Options: DENY',
      'Referrer-Policy: strict-origin-when-cross-origin',
      'Permissions-Policy: accelerometer=()',
      'Cross-Origin-Opener-Policy: same-origin',
    ]) {
      expect(file).toContain(`\n  ${header}`);
    }
    expect(file).toContain('camera=()');
    expect(file).toContain('microphone=()');
    expect(file).toContain('geolocation=()');
  });
});
