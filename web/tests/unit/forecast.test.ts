/** The arithmetic behind the GridCast demo, and the data it ships with. */
import { describe, expect, it } from 'vitest';

import data from '../../src/data/gridcast-demo.json';
import { axisRange, clock, halfHours, KNOT_HOURS, meanError, verdict } from '../../src/scripts/demos/forecast.ts';

describe('halfHours', () => {
  it('goes through every point the visitor set, every fourth half-hour', () => {
    const knots = [3, 9, 2, 2, 7, 8, 8.5, 1, 4, 4, 6, 5].map((n) => n * 1000);
    const values = halfHours(5000, knots);
    expect(values).toHaveLength(48);
    KNOT_HOURS.forEach((hour, i) => expect(values[hour * 2 - 1]).toBeCloseTo(knots[i] as number, 6));
  });

  it('never goes past the points on either side', () => {
    const points = [5000, 3000, 9000, 2000, 2000, 7000, 8000, 8500, 1000, 4000, 4000, 6000, 5000];
    const values = halfHours(points[0] as number, points.slice(1));
    values.forEach((value, i) => {
      const [a, b] = [points[Math.floor(i / 4)] as number, points[Math.floor(i / 4) + 1] as number];
      expect(value).toBeGreaterThanOrEqual(Math.min(a, b) - 1e-6);
      expect(value).toBeLessThanOrEqual(Math.max(a, b) + 1e-6);
    });
  });

  it('is flat for an untouched forecast', () => {
    expect(new Set(halfHours(4321, KNOT_HOURS.map(() => 4321)))).toEqual(new Set([4321]));
  });
});

describe('scoring', () => {
  it('averages the misses, whichever way they go', () => {
    expect(meanError([10, 20, 30], [13, 14, 30])).toBe(3);
    expect(() => meanError([1], [1, 2])).toThrow();
  });

  it('names the winner, and a tie as shown', () => {
    expect(verdict(1200.2, 316.4)).toBe('GridCast wins: 316 MW off on average. You were 1,200 MW off.');
    expect(verdict(200, 316)).toBe('You win! You were 200 MW off on average, GridCast 316 MW.');
    expect(verdict(316.4, 315.9)).toBe('A tie: you were both 316 MW off on average.');
  });

  it('writes times on a 12-hour clock', () => {
    expect([-18, 0, 2, 12, 18, 24].map(clock)).toEqual(['6 am', '12 am', '2 am', '12 pm', '6 pm', '12 am']);
  });
});

describe('the days it ships', () => {
  it('fit on an axis chosen from the day before alone', () => {
    for (const [name, day] of Object.entries(data.days)) {
      const [low, high] = axisRange(day.before);
      const all = [...day.before, ...day.actual, ...day.model, ...day.low, ...day.high];
      expect(Math.min(...all), name).toBeGreaterThanOrEqual(low);
      expect(Math.max(...all), name).toBeLessThanOrEqual(high);
    }
  });
});
