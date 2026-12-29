/** The grid of the edge_royale demo: one square per game, filled column by column. */
export const COLUMNS = 25;
/** The space between two squares, as a share of a grid step. */
export const GAP = 0.2;

/** Squares `from` up to (not including) `to`, of `total`, as one path. */
export function squares(from: number, to: number, total: number): string {
  const rows = total / COLUMNS;
  const side = 1 - GAP;
  let path = '';
  for (let i = from; i < to; i += 1) path += `M${Math.floor(i / rows)} ${i % rows}h${side}v${side}h-${side}z`;
  return path;
}
