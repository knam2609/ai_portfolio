/**
 * `<vn-index-demo>`: one set of forecasts, ranked three ways (docs/PLAN.md, "Demos").
 *
 * The rows and their numbers are in the page, from the project's own results table. This
 * orders them by the chosen measure: nothing is fetched or sent.
 */
import { part, reducedMotion } from './svg.ts';

export type Metric = 'mae' | 'rmse' | 'direction';

interface Measure {
  scale: string;
  /** What the ranking shows; tests/dist checks each against the numbers. */
  caption: string;
  higherIsBetter: boolean;
  /** The value of a full bar, or the largest value if not given. */
  full?: number;
  format: (value: number) => string;
}

const MEASURES: Record<Metric, Measure> = {
  mae: {
    scale: 'Average miss, in index points. Shorter is better.',
    caption: 'NeuralProphet wins, but the other two deep models lose to the simple baseline.',
    higherIsBetter: false,
    format: (value) => value.toFixed(1),
  },
  rmse: {
    scale: 'Average miss when big ones count more. Shorter is better.',
    caption: 'NeuralProphet still wins. The other two fall further behind the baseline.',
    higherIsBetter: false,
    format: (value) => value.toFixed(1),
  },
  direction: {
    scale: 'Ups and downs called right. Longer is better.',
    caption: 'NeuralProphet drops to last, and the baseline ties for first.',
    higherIsBetter: true,
    full: 100,
    format: (value) => `${value}%`,
  },
};

/** Each value's place, starting at 1; equal values share one. */
export function places(values: readonly number[], higherIsBetter: boolean): number[] {
  return values.map((value) => 1 + values.filter((other) => (higherIsBetter ? other > value : other < value)).length);
}

class VnIndexDemo extends HTMLElement {
  /** In the order of the project's table, which settles ties. */
  private rows: HTMLElement[] = [];

  connectedCallback(): void {
    this.rows = [...this.querySelectorAll<HTMLElement>('.vn-row')];
    for (const input of this.querySelectorAll<HTMLInputElement>('input[type="radio"]')) {
      input.addEventListener('change', () => this.show(input.value as Metric, !reducedMotion()));
      if (input.checked) this.show(input.value as Metric, false);
    }
  }

  private show(metric: Metric, slide: boolean): void {
    const { scale, caption, higherIsBetter, full, format } = MEASURES[metric];
    part(this, 'scale').textContent = scale;
    part(this, 'caption').textContent = caption;

    const { rows } = this;
    const values = rows.map((row) => Number(row.dataset[metric]));
    const most = full ?? Math.max(...values);
    const ranks = places(values, higherIsBetter);
    rows.forEach((row, i) => {
      const value = values[i] as number;
      (row.querySelector('.vn-rank') as HTMLElement).textContent = String(ranks[i]);
      (row.querySelector('.vn-value') as HTMLElement).textContent = format(value);
      (row.querySelector('.vn-bar') as HTMLElement).style.width = `${(100 * value) / most}%`;
    });

    // The list itself is reordered, so it reads in the right order too; each row then
    // slides from where it was.
    const tops = rows.map((row) => row.getBoundingClientRect().top);
    const order = rows.map((_, i) => i).sort((a, b) => (ranks[a] as number) - (ranks[b] as number));
    part(this, 'list').append(...order.map((i) => rows[i] as HTMLElement));
    if (!slide) return;
    rows.forEach((row, i) => {
      const moved = (tops[i] as number) - row.getBoundingClientRect().top;
      if (moved) row.animate([{ transform: `translateY(${moved}px)` }, { transform: 'none' }], { duration: 450, easing: 'ease-out' });
    });
  }
}

if (!customElements.get('vn-index-demo')) customElements.define('vn-index-demo', VnIndexDemo);
