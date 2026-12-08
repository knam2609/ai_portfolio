import { describe, expect, it } from 'vitest';

import { parseKnownPages, sourceLink, sourceLinks } from '../../src/scripts/chat/links.ts';

const known = parseKnownPages(
  JSON.stringify([
    { slug: 'gridcast', title: 'GridCast-AU' },
    { slug: 'edge-royale', title: 'edge_royale' },
  ]),
);

describe('source links (AGENTS.md rule 5)', () => {
  it('links known project pages and the About page, with the site’s own titles', () => {
    expect(sourceLink('/projects/gridcast', known)).toEqual({ href: '/projects/gridcast/', title: 'GridCast-AU' });
    expect(sourceLink('/projects/edge-royale/', known)).toEqual({
      href: '/projects/edge-royale/',
      title: 'edge_royale',
    });
    expect(sourceLink('/about', known)).toEqual({ href: '/about/', title: 'About Nam' });
  });

  it.each([
    'javascript:alert(1)',
    'JavaScript:alert(1)',
    'data:text/html,<script>alert(1)</script>',
    'https://evil.example/projects/gridcast',
    '//evil.example/projects/gridcast',
    '/\\evil.example',
    '/projects/unknown',
    '/projects/GridCast',
    '/projects/gridcast/../../evil',
    '/projects/gridcast?x=1',
    '/projects/gridcast#x',
    '/projects/grid%63ast',
    '/projects/gridcast\n',
    ' /projects/gridcast',
    '/projects/',
    '/privacy',
    '/aboutx',
    '',
  ])('refuses %j', (url) => {
    expect(sourceLink(url, known)).toBeNull();
  });

  it('refuses non-strings', () => {
    for (const url of [null, undefined, 42, {}, ['/about']]) {
      expect(sourceLink(url, known)).toBeNull();
    }
  });

  it('ignores the server’s titles, de-duplicates and caps the list', () => {
    const payload = {
      sources: [
        { title: '<img src=x onerror=alert(1)>', url: '/projects/gridcast' },
        { title: 'dupe', url: '/projects/gridcast/' },
        { title: 'evil', url: 'javascript:alert(1)' },
        { title: 'About', url: '/about' },
        { title: 'Edge', url: '/projects/edge-royale' },
      ],
    };
    expect(sourceLinks(payload, known)).toEqual([
      { href: '/projects/gridcast/', title: 'GridCast-AU' },
      { href: '/about/', title: 'About Nam' },
      { href: '/projects/edge-royale/', title: 'edge_royale' },
    ]);
    expect(sourceLinks(payload, known, 1)).toHaveLength(1);
  });

  it('treats malformed payloads as no links', () => {
    for (const payload of [null, 'x', 1, {}, { sources: 'x' }, { sources: [null, 1, 'x', {}] }]) {
      expect(sourceLinks(payload, known)).toEqual([]);
    }
  });

  it('fails closed on a bad project list', () => {
    expect(parseKnownPages('not json').projects.size).toBe(0);
    expect(parseKnownPages(undefined).projects.size).toBe(0);
    const odd = parseKnownPages(JSON.stringify([{ slug: '../x', title: 'x' }, { slug: 'ok', title: 1 }]));
    expect(odd.projects.size).toBe(0);
  });
});
