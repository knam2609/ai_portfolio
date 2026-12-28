import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { HOME_SUGGESTIONS, PANEL_SUGGESTIONS } from '../../src/lib/suggestions.ts';

const golden = readFileSync(new URL('../../../tools/evals/golden.yaml', import.meta.url), 'utf8');
const asked = new Set([...golden.matchAll(/^    ask: (.+)$/gm)].map((m) => m[1]?.trim().toLowerCase()));

describe('suggested questions', () => {
  it('are all golden cases in the chat evaluation', () => {
    expect(asked.size).toBeGreaterThan(30);
    for (const question of [...HOME_SUGGESTIONS, ...PANEL_SUGGESTIONS]) {
      expect(asked.has(question.toLowerCase()), question).toBe(true);
    }
  });
});
