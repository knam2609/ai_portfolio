/**
 * AGENTS.md rule 5: model output is shown only with textContent or created nodes. This
 * keeps every HTML-parsing sink out of the site's source, so no future change can route
 * stream text through one by accident.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

const SRC = fileURLToPath(new URL('../../src', import.meta.url));

const SINKS: [string, RegExp][] = [
  ['innerHTML', /\binnerHTML\b/],
  ['outerHTML', /\bouterHTML\b/],
  ['insertAdjacentHTML', /\binsertAdjacentHTML\b/],
  ['document.write', /\bdocument\s*\.\s*write(?:ln)?\b/],
  ['set:html', /\bset:html\b/],
  ['dangerouslySetInnerHTML', /\bdangerouslySetInnerHTML\b/],
  ['DOMParser', /\bDOMParser\b/],
  ['createContextualFragment', /\bcreateContextualFragment\b/],
  ['setHTMLUnsafe / parseHTMLUnsafe', /\b(?:set|parse)HTML(?:Unsafe)?\b/],
  ['srcdoc', /\bsrcdoc\b/],
  ['eval', /\beval\s*\(/],
  ['new Function', /\bnew\s+Function\s*\(/],
  ['string setTimeout', /\bset(?:Timeout|Interval)\s*\(\s*['"`]/],
];

function files(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return files(path);
    return /\.(ts|js|mjs|astro|md|mdx)$/.test(entry.name) ? [path] : [];
  });
}

describe('no HTML-parsing sinks in src/', () => {
  const sources = files(SRC);

  it('finds the source files', () => {
    expect(sources.some((f) => f.endsWith('widget.ts'))).toBe(true);
    expect(sources.length).toBeGreaterThan(5);
  });

  it('uses none of them', () => {
    const hits: string[] = [];
    for (const file of sources) {
      readFileSync(file, 'utf8')
        .split('\n')
        .forEach((line, i) => {
          for (const [name, pattern] of SINKS) {
            if (pattern.test(line)) hits.push(`${relative(SRC, file)}:${i + 1}: ${name}`);
          }
        });
    }
    expect(hits).toEqual([]);
  });

  it('would catch one', () => {
    const line = 'el.innerHTML = text;';
    expect(SINKS.some(([, p]) => p.test(line))).toBe(true);
  });
});
