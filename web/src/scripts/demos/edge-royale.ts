/**
 * `<edge-royale-demo>`: the old Edger against the new one (docs/PLAN.md, "Demos").
 *
 * Both played 200 games against the same rule-based bot. Won games fill the grid from the
 * left, so it reads as a bar; which game was won when isn't shown, because the report
 * gives only the totals. The numbers are bundled: nothing is fetched or sent.
 */
import data from '../../data/edge-royale-demo.json';
import { squares } from './squares.ts';
import { animate, part } from './svg.ts';

type Version = keyof typeof data.wins;

/** Every claim is on the project's page: 12 runs, a rule set in advance, one attempt. */
const CAPTIONS: Record<Version, string> = {
  old: `It won ${data.wins.old} of ${data.games} games: about even.`,
  new: `It won ${data.wins.new} of ${data.games}. It was the pick of 12 training runs, with one try at this test.`,
};
const DURATION_MS = 1200;

class EdgeRoyaleDemo extends HTMLElement {
  private wins = 0;
  private stop = () => {};

  connectedCallback(): void {
    for (const input of this.querySelectorAll<HTMLInputElement>('input[type="radio"]')) {
      input.addEventListener('change', () => this.show(input.value as Version, DURATION_MS));
      if (input.checked) this.show(input.value as Version, 0);
    }
  }

  disconnectedCallback(): void {
    this.stop();
  }

  private show(version: Version, durationMs: number): void {
    this.stop();
    part(this, 'caption').textContent = CAPTIONS[version];
    const from = this.wins;
    const paint = (progress: number) => {
      this.wins = Math.round(from + (data.wins[version] - from) * progress);
      part(this, 'won').textContent = String(this.wins);
      part(this, 'lost').textContent = String(data.games - this.wins);
      part(this, 'won-squares').setAttribute('d', squares(0, this.wins, data.games));
      part(this, 'lost-squares').setAttribute('d', squares(this.wins, data.games, data.games));
    };
    if (durationMs) this.stop = animate(durationMs, paint);
    else paint(1);
  }
}

if (!customElements.get('edge-royale-demo')) customElements.define('edge-royale-demo', EdgeRoyaleDemo);
