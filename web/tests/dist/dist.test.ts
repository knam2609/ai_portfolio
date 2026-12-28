/**
 * Checks on the built site (run `npm run build` first, with the same environment).
 *
 * - The CSP in _headers matches the API URL the widget was built with (docs/PLAN.md:
 *   "a test keeps the CSP's connect-src in sync with the API URL in config").
 * - No page needs 'unsafe-inline': no inline scripts or styles, no event-handler
 *   attributes, no javascript: URLs, and every script and stylesheet is our own file.
 * - Every page has the widget markup the script expects, and every internal link resolves.
 * - The privacy page publishes the system prompt the API actually uses (AGENTS.md rule 3).
 */
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

import { Window } from 'happy-dom';
import { beforeAll, describe, expect, it } from 'vitest';

import { contentSecurityPolicy } from '../../integrations/headers.ts';
import { loadSiteConfig, SITE_ORIGIN } from '../../src/site-config.ts';

const DIST = fileURLToPath(new URL('../../dist', import.meta.url));
const REPO = fileURLToPath(new URL('../../..', import.meta.url));
const config = loadSiteConfig(process.env);

function walk(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)],
  );
}

interface Page {
  path: string;
  doc: Document;
  html: string;
}

let pages: Page[] = [];

beforeAll(() => {
  if (!existsSync(join(DIST, 'index.html'))) {
    throw new Error('dist/ is missing: run `npm run build` before `npm run test:dist`');
  }
  const window = new Window();
  pages = walk(DIST)
    .filter((f) => f.endsWith('.html'))
    .map((file) => {
      const html = readFileSync(file, 'utf8');
      const doc = new window.DOMParser().parseFromString(html, 'text/html') as unknown as Document;
      return { path: '/' + relative(DIST, file), doc, html };
    });
});

describe('_headers', () => {
  it('carries the CSP built from the same API URL as the widget', () => {
    const headers = readFileSync(join(DIST, '_headers'), 'utf8');
    expect(headers).toContain(`  Content-Security-Policy: ${contentSecurityPolicy(config)}\n`);
    expect(headers).toContain(`connect-src ${config.apiOrigin};`);
    for (const page of pages) {
      expect(page.doc.querySelector('chat-widget')?.getAttribute('data-api'), page.path).toBe(config.apiOrigin);
    }
  });
});

describe('pages work under the strict CSP', () => {
  it('builds every page', () => {
    const paths = pages.map((p) => p.path).sort();
    expect(paths).toEqual(
      expect.arrayContaining(['/index.html', '/about/index.html', '/privacy/index.html', '/projects/index.html', '/404.html']),
    );
  });

  it('has no inline scripts, and loads scripts only from /_astro/', () => {
    for (const { path, doc } of pages) {
      for (const script of doc.querySelectorAll('script')) {
        const src = script.getAttribute('src');
        expect(src, `${path}: inline <script>`).toBeTruthy();
        expect(src, path).toMatch(/^\/_astro\/[\w.-]+\.js$/);
        expect(script.textContent?.trim(), path).toBe('');
      }
    }
  });

  it('has no inline styles, and loads stylesheets only from /_astro/', () => {
    for (const { path, doc, html } of pages) {
      expect(doc.querySelectorAll('style').length, `${path}: <style>`).toBe(0);
      expect(doc.querySelectorAll('[style]').length, `${path}: style=""`).toBe(0);
      expect(html, path).not.toMatch(/\sstyle\s*=/i);
      for (const link of doc.querySelectorAll('link[rel="stylesheet"]')) {
        expect(link.getAttribute('href'), path).toMatch(/^\/_astro\/[\w.-]+\.css$/);
      }
    }
  });

  it('has no event-handler attributes or javascript: URLs', () => {
    for (const { path, doc } of pages) {
      for (const el of doc.querySelectorAll('*')) {
        for (const attr of el.getAttributeNames()) {
          expect(attr.startsWith('on'), `${path}: <${el.tagName.toLowerCase()} ${attr}>`).toBe(false);
          const value = el.getAttribute(attr) ?? '';
          expect(value.replace(/\s/g, '').toLowerCase(), `${path}: ${attr}`).not.toMatch(/^(javascript|vbscript|data:text):/);
        }
      }
    }
  });

  it('loads images only from this site', () => {
    for (const { path, doc } of pages) {
      for (const img of doc.querySelectorAll('img')) {
        expect(img.getAttribute('src'), path).toMatch(/^\/_astro\//);
        for (const candidate of (img.getAttribute('srcset') ?? '').split(',').filter(Boolean)) {
          expect(candidate.trim(), path).toMatch(/^\/_astro\//);
        }
        expect(img.hasAttribute('alt'), `${path}: img without alt`).toBe(true);
      }
    }
  });
});

describe('page structure and accessibility basics', () => {
  it('has a language, a title, one h1, a skip link and a main landmark', () => {
    for (const { path, doc } of pages) {
      expect(doc.documentElement.getAttribute('lang'), path).toBe('en-AU');
      expect(doc.title.trim(), path).not.toBe('');
      expect(doc.querySelectorAll('h1').length, `${path}: h1 count`).toBe(1);
      expect(doc.querySelector('a.skip-link')?.getAttribute('href'), path).toBe('#main');
      expect(doc.querySelectorAll('main#main').length, path).toBe(1);
    }
  });

  it('points canonical and og:url at the page on the real site', () => {
    for (const { path, doc } of pages) {
      const canonical = doc.querySelector('link[rel="canonical"]')?.getAttribute('href') ?? '';
      expect(canonical.startsWith(`${SITE_ORIGIN}/`), `${path}: ${canonical}`).toBe(true);
      // 404.html is served with status 404 for any missing path, so its canonical
      // (/404/) is never used; every other page's must be its own URL.
      if (path !== '/404.html') {
        expect(canonical, path).toBe(`${SITE_ORIGIN}${path.replace(/index\.html$/, '')}`);
      }
      expect(doc.querySelector('meta[property="og:url"]')?.getAttribute('content'), path).toBe(canonical);
    }
  });

  it('has the chat widget markup the script needs', () => {
    const widget = readFileSync(fileURLToPath(new URL('../../src/scripts/chat/widget.ts', import.meta.url)), 'utf8');
    const refs = [...widget.matchAll(/ref(?:<\w+>)?\('([a-z]+)'\)/g)].map((m) => m[1]);
    expect(refs.length).toBeGreaterThan(8);
    for (const { path, doc } of pages) {
      const el = doc.querySelector('chat-widget');
      expect(el, path).not.toBeNull();
      for (const ref of refs) {
        expect(el?.querySelector(`[data-ref="${ref}"]`), `${path}: data-ref=${ref}`).not.toBeNull();
      }
      expect(el?.getAttribute('data-sitekey'), path).toBe(config.turnstileSiteKey);
    }
  });

  it('lists exactly the knowledge base projects in the widget allowlist', () => {
    const slugs = readdirSync(join(REPO, 'knowledge/projects'))
      .filter((f) => f.endsWith('.md'))
      .map((f) => f.slice(0, -3))
      .sort();
    const home = pages.find((p) => p.path === '/index.html');
    const listed = JSON.parse(home?.doc.querySelector('chat-widget')?.getAttribute('data-projects') ?? '[]') as {
      slug: string;
    }[];
    expect(listed.map((p) => p.slug).sort()).toEqual(slugs);
    for (const slug of slugs) {
      expect(existsSync(join(DIST, 'projects', slug, 'index.html')), slug).toBe(true);
    }
  });

  it('has no broken internal links', () => {
    const broken: string[] = [];
    for (const { path, doc } of pages) {
      for (const a of doc.querySelectorAll('a[href]')) {
        const href = a.getAttribute('href') ?? '';
        if (!href.startsWith('/') || href.startsWith('//')) continue;
        const target = href.split('#')[0] ?? '';
        const file = target.endsWith('/') ? join(DIST, target, 'index.html') : join(DIST, target);
        if (!existsSync(file) && !existsSync(join(DIST, target, 'index.html'))) broken.push(`${path} -> ${href}`);
      }
    }
    expect(broken).toEqual([]);
  });

  it('opens external links only over https', () => {
    for (const { path, doc } of pages) {
      for (const a of doc.querySelectorAll('a[href]')) {
        const href = a.getAttribute('href') ?? '';
        if (href.startsWith('/') || href.startsWith('#')) continue;
        expect(href, path).toMatch(/^https:\/\//);
      }
    }
  });
});

describe('short pages, with the detail one click away', () => {
  const words = (text: string) => text.split(/\s+/).filter((w) => /[\p{L}\p{N}]/u.test(w));

  /** The words of <main> a visitor sees before opening anything. */
  function visibleWords(doc: Document): number {
    const main = doc.querySelector('main')?.cloneNode(true) as Element;
    for (const details of main.querySelectorAll('details:not([open])')) {
      for (const child of [...details.children]) {
        if (child.tagName !== 'SUMMARY') child.remove();
      }
    }
    // Neighbouring blocks have no space between them in the built HTML.
    const text: string[] = [];
    const walkText = (node: Node) => {
      if (node.nodeType === 3) text.push(node.textContent ?? '');
      node.childNodes.forEach(walkText);
    };
    walkText(main);
    return words(text.join(' ')).length;
  }

  it('stays within each page\'s word budget', () => {
    const over: string[] = [];
    for (const { path, doc } of pages) {
      const budget =
        path === '/index.html' ? 190 : path === '/about/index.html' ? 330 : /^\/projects\/./.test(path) ? 160 : null;
      if (budget === null) continue;
      const count = visibleWords(doc);
      if (count > budget) over.push(`${path}: ${count} words, budget ${budget}`);
    }
    expect(over).toEqual([]);
  });

  it('still publishes every word of the knowledge base the chatbot answers from', () => {
    // Markdown syntax and typographic quotes aside, each document's words must be on its page.
    const plain = (text: string) =>
      words(text.replace(/[’‘]/g, "'").replace(/[“”]/g, '"').replace(/[*`#|[\]()"]/g, ' ')).map((w) =>
        w.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, ''),
      );
    const missing: string[] = [];
    const check = (file: string, path: string) => {
      const markdown = readFileSync(join(REPO, 'knowledge', file), 'utf8').replace(/^---\n[\s\S]*?\n---\n/, '');
      const page = pages.find((p) => p.path === path);
      const onPage = new Set(plain(page?.doc.querySelector('main')?.innerHTML.replace(/<[^>]+>/g, ' ').replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>') ?? ''));
      for (const word of plain(markdown)) {
        if (word && !onPage.has(word)) missing.push(`${file}: ${word}`);
      }
    };
    for (const id of ['profile', 'experience', 'education', 'skills', 'faq']) check(`${id}.md`, '/about/index.html');
    for (const file of readdirSync(join(REPO, 'knowledge/projects')).filter((f) => f.endsWith('.md'))) {
      check(`projects/${file}`, `/projects/${file.slice(0, -3)}/index.html`);
    }
    expect(missing).toEqual([]);
  });
});

describe('page transitions', () => {
  it('names each project cover once per page, with a rule for every project', () => {
    const css = walk(DIST)
      .filter((f) => f.endsWith('.css'))
      .map((f) => readFileSync(f, 'utf8'))
      .join('');
    const slugs = readdirSync(join(REPO, 'knowledge/projects'))
      .filter((f) => f.endsWith('.md'))
      .map((f) => f.slice(0, -3));
    for (const slug of slugs) {
      expect(css, slug).toMatch(new RegExp(`\\.cover-${slug}\\s*\\{\\s*view-transition-name:\\s*cover-${slug}\\b`));
      for (const path of ['/index.html', '/projects/index.html', `/projects/${slug}/index.html`]) {
        const page = pages.find((p) => p.path === path);
        // Two elements with one name cancel the whole transition.
        expect(page?.doc.querySelectorAll(`img.cover-${slug}`).length, `${path}: ${slug}`).toBe(1);
      }
    }
  });
});

describe('privacy page', () => {
  it('publishes the system prompt the API uses, word for word', () => {
    const prompt = readFileSync(join(REPO, 'api/prompts/system.txt'), 'utf8');
    const page = pages.find((p) => p.path === '/privacy/index.html');
    expect(page?.doc.querySelector('pre.prompt')?.textContent).toBe(prompt);
  });
});

describe('static assets', () => {
  it('ships SVGs with no scripts, handlers or external references', () => {
    for (const file of walk(DIST).filter((f) => f.endsWith('.svg'))) {
      const svg = readFileSync(file, 'utf8');
      expect(svg, file).not.toMatch(/<script|\son\w+\s*=|<foreignObject|javascript:|href\s*=\s*["']https?:/i);
    }
  });
});
