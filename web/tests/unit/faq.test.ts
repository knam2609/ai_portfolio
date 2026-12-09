import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { FaqError, parseFaq } from '../../src/lib/faq.ts';

describe('parseFaq', () => {
  it('parses the real knowledge/faq.md', () => {
    const faq = parseFaq(readFileSync(new URL('../../../knowledge/faq.md', import.meta.url), 'utf8'));
    expect(faq.title).toBe('Frequently asked questions');
    expect(faq.items.length).toBeGreaterThanOrEqual(5);
    for (const item of faq.items) {
      expect(item.question).not.toBe('');
      expect(item.answer.length).toBeGreaterThan(0);
    }
    expect(faq.items.map((i) => i.question)).toContain('How does this chatbot work?');
  });

  it('joins wrapped lines and splits paragraphs', () => {
    const faq = parseFaq('# FAQ\n\n## Q one?\n\nLine one\nline two.\n\nSecond para.\n\n## Q two?\nAnswer.\n');
    expect(faq.items).toEqual([
      { question: 'Q one?', answer: ['Line one line two.', 'Second para.'] },
      { question: 'Q two?', answer: ['Answer.'] },
    ]);
  });

  it('allows underscores, as in edge_royale', () => {
    expect(parseFaq('# FAQ\n## Which?\nedge_royale and vn_index.\n').items[0]?.answer).toEqual([
      'edge_royale and vn_index.',
    ]);
  });

  it.each([
    ['a link', 'See [GitHub](https://github.com).'],
    ['emphasis', 'This is **bold**.'],
    ['code', 'Run `npm`.'],
    ['HTML', 'Hello <b>there</b>.'],
    ['a bullet list', '- one'],
    ['a numbered list', '1. one'],
    ['a quote', '> quoted'],
    ['a table', '| a | b |'],
  ])('rejects %s instead of showing raw Markdown', (_, line) => {
    expect(() => parseFaq(`# FAQ\n## Q?\n${line}\n`)).toThrow(FaqError);
  });

  it('rejects structural mistakes', () => {
    expect(() => parseFaq('## Q?\nA.\n')).toThrow(/Title/);
    expect(() => parseFaq('# FAQ\nIntro text.\n## Q?\nA.\n')).toThrow(/before the first/);
    expect(() => parseFaq('# FAQ\n## Q?\n\n## R?\nA.\n')).toThrow(/no answer/);
    expect(() => parseFaq('# FAQ\n### Q?\nA.\n')).toThrow(/## /);
    expect(() => parseFaq('# FAQ\n## Q?\nA.\n# Again\n')).toThrow(/one "# Title"/);
  });
});
