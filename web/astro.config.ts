import { fileURLToPath } from 'node:url';

import { defineConfig } from 'astro/config';

import { securityHeadersIntegration } from './integrations/headers.ts';
import { SITE_ORIGIN, siteConfig } from './src/site-config.ts';

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

export default defineConfig({
  site: SITE_ORIGIN,
  output: 'static',
  trailingSlash: 'ignore',
  build: {
    format: 'directory',
    // The CSP has no 'unsafe-inline': every stylesheet and script is a file.
    inlineStylesheets: 'never',
  },
  compressHTML: true,
  devToolbar: { enabled: false },
  markdown: {
    // Highlighters write style="" attributes, which the CSP blocks. The knowledge base
    // has no code blocks anyway.
    syntaxHighlight: false,
  },
  integrations: [securityHeadersIntegration(siteConfig)],
  vite: {
    build: {
      // Never inline assets as data: URLs or inline scripts; ship them as files.
      assetsInlineLimit: 0,
    },
    server: {
      fs: {
        // The dev server may serve the site and the knowledge base (for snapshot images).
        // Nothing else in the repo (secrets, private_terms.txt) is servable.
        strict: true,
        allow: [here('./'), here('../knowledge')],
      },
    },
  },
});
