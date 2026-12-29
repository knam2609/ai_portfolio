/** The VN-Index demo's numbers, read from the project page's own results table. */
export interface ModelResult {
  model: string;
  mae: number;
  rmse: number;
  /** Share of up and down moves called right, in percent. */
  direction: number;
}

export interface ModelRun {
  /** The day of the run, as the page writes it. */
  date: string;
  results: ModelResult[];
}

const HEADER = 'Model, MAE, RMSE, Directional accuracy';

export function modelRun(markdown: string): ModelRun {
  const date = /On the run of (\d{1,2} \w+ \d{4}):/.exec(markdown)?.[1];
  const [header, , ...rows] = markdown
    .split('\n')
    .filter((line) => line.startsWith('|'))
    .map((line) => line.split('|').slice(1, -1).map((cell) => cell.trim()));
  if (!date || header?.join(', ') !== HEADER) {
    throw new Error(`the VN-Index page has no dated results table with the columns ${HEADER}`);
  }
  const results = rows.map(([model = '', ...cells]) => {
    const [mae, rmse, direction] = cells.map((cell) => Number(cell.replace(/%$/, ''))) as [number, number, number];
    if (!model || ![mae, rmse, direction].every((n) => n > 0)) throw new Error(`a bad row in the VN-Index results: ${model}`);
    return { model, mae, rmse, direction };
  });
  return { date, results };
}
