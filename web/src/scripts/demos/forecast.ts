/** The arithmetic of the GridCast demo: a drawn line, and how far off it was. */

/** A drawn forecast is set at every second hour of the day ahead. */
export const KNOT_HOURS = [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24] as const;

/**
 * The half-hourly forecast through the knots: 48 values, the first at 00:30. The curve
 * starts at the last known value and is monotone between knots (Fritsch and Carlson), so
 * it never bulges past a point the visitor set.
 */
export function halfHours(start: number, knots: readonly number[]): number[] {
  const points = [start, ...knots];
  const step = 4; // half-hours between knots
  const slopes = points.slice(1).map((value, i) => (value - (points[i] as number)) / step);
  const tangents = points.map((_, i) => {
    const before = slopes[i - 1];
    const after = slopes[i];
    if (before === undefined) return after ?? 0;
    if (after === undefined) return before;
    // The harmonic mean keeps the curve monotone; a turning point is flat.
    return before * after <= 0 ? 0 : (2 * before * after) / (before + after);
  });
  const values: number[] = [];
  for (let i = 0; i < points.length - 1; i += 1) {
    const [a, b] = [points[i] as number, points[i + 1] as number];
    const [ta, tb] = [(tangents[i] as number) * step, (tangents[i + 1] as number) * step];
    for (let k = 1; k <= step; k += 1) {
      const t = k / step;
      const [t2, t3] = [t * t, t * t * t];
      values.push((2 * t3 - 3 * t2 + 1) * a + (t3 - 2 * t2 + t) * ta + (3 * t2 - 2 * t3) * b + (t3 - t2) * tb);
    }
  }
  return values;
}

/** Mean absolute error, in the values' own unit. */
export function meanError(forecast: readonly number[], actual: readonly number[]): number {
  if (forecast.length !== actual.length) throw new Error('forecast and actual differ in length');
  return actual.reduce((sum, value, i) => sum + Math.abs(value - (forecast[i] as number)), 0) / actual.length;
}

/**
 * The chart's range in whole gigawatts. It comes only from the day before, with room on
 * both sides, so the axis gives nothing away about the day being forecast.
 */
export function axisRange(before: readonly number[]): [number, number] {
  const room = 1500;
  return [
    Math.max(0, Math.floor((Math.min(...before) - room) / 1000) * 1000),
    Math.ceil((Math.max(...before) + room) / 1000) * 1000,
  ];
}

/** 0 -> "12 am", 13 -> "1 pm", 24 -> "12 am". */
export function clock(hour: number): string {
  const h = ((hour % 24) + 24) % 24;
  return `${h % 12 || 12} ${h < 12 ? 'am' : 'pm'}`;
}

/** The score, in words. */
export function verdict(you: number, model: number): string {
  const [mine, its] = [Math.round(you), Math.round(model)];
  const format = (mw: number) => `${mw.toLocaleString('en-AU')} MW`;
  if (mine === its) return `A tie: you were both ${format(its)} off on average.`;
  return mine < its
    ? `You win! You were ${format(mine)} off on average, GridCast ${format(its)}.`
    : `GridCast wins: ${format(its)} off on average. You were ${format(mine)} off.`;
}
