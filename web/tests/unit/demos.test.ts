/** The parts of the demos that work without a page: reading, ranking and drawing. */
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { modelRun } from '../../src/lib/vn-index.ts';
import { COLUMNS, squares } from '../../src/scripts/demos/squares.ts';

const PAGE = readFileSync(fileURLToPath(new URL('../../../knowledge/projects/vn-index.md', import.meta.url)), 'utf8');

describe('the VN-Index results table', () => {
  it('is read from the project page', () => {
    expect(modelRun(PAGE)).toEqual({
      date: '1 December 2026',
      results: [
        { model: 'Exponential smoothing', mae: 22.5, rmse: 26.4, direction: 61 },
        { model: 'NeuralProphet', mae: 20.6, rmse: 24.5, direction: 33 },
        { model: 'LSTM', mae: 23.1, rmse: 34.9, direction: 56 },
        { model: 'Transformer', mae: 27.0, rmse: 46.0, direction: 61 },
      ],
    });
  });

  it('stops the build if the page changes shape', () => {
    expect(() => modelRun(PAGE.replace('| Model | MAE | RMSE |', '| Model | RMSE | MAE |'))).toThrow(/columns/);
    expect(() => modelRun(PAGE.replace('On the run of 1 December 2026:', 'Lately:'))).toThrow(/dated/);
    expect(() => modelRun(PAGE.replace('| 22.5 |', '| n/a |'))).toThrow(/bad row.*Exponential smoothing/);
    expect(() => modelRun('No table here.')).toThrow();
  });
});

describe('the squares of the edge_royale demo', () => {
  const corners = (path: string) => [...path.matchAll(/M(\d+) (\d+)/g)].map(([, x, y]) => [Number(x), Number(y)]);

  it('fill column by column, so the grid reads as a bar', () => {
    expect(corners(squares(0, 9, 200))).toEqual([[0, 0], [0, 1], [0, 2], [0, 3], [0, 4], [0, 5], [0, 6], [0, 7], [1, 0]]);
  });

  it('cover every game once, however they are split', () => {
    for (const won of [0, 1, 104, 187, 200]) {
      const all = [...corners(squares(0, won, 200)), ...corners(squares(won, 200, 200))].map(String);
      expect(all).toHaveLength(200);
      expect(new Set(all).size).toBe(200);
      expect(Math.max(...corners(squares(0, 200, 200)).map(([x]) => x as number))).toBe(COLUMNS - 1);
    }
  });
});
