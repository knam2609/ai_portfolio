/**
 * `<minime-demo>`: how much of the training mix should be Nam's own chat?
 * (docs/PLAN.md, "Demos")
 *
 * A slider picks one of the four mixes the study trained. Each panel shows the model's
 * perplexity as that many dots: the options it is torn between for the next word piece.
 * The numbers are bundled (tools/build_demo_data.py): nothing is fetched or sent.
 */
import data from '../../data/minime-demo.json';
import { part, reducedMotion, whole } from './svg.ts';

type Panel = 'voice' | 'general';
const PANELS: Panel[] = ['voice', 'general'];

/** What each mix shows, by its share of chat. Every claim is a result in the study. */
const CAPTIONS: Record<number, string> = {
  0: "Without his chat, it can't guess how he writes.",
  25: 'A quarter is enough to catch his voice. The final model was tuned on this mix.',
  50: 'His voice at its best, for a little general ability.',
  100: 'Only his chat: it overfits, and gets worse at both.',
};

const SIZE = 320;
const MOST = Math.max(...data.mixes.flatMap((mix) => [mix.voice, mix.general]));
/** Dots sit on a sunflower spiral, evenly spaced at any count; the most fill the panel. */
const SPACING = (SIZE / 2 - 4) / Math.sqrt(MOST);
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
const DURATION_MS = 600;

/** `count` dots as one path: each is a zero-length line with round ends. */
export function dots(count: number): string {
  let path = '';
  for (let i = 0; i < Math.round(count); i += 1) {
    const radius = SPACING * Math.sqrt(i + 0.5);
    const angle = i * GOLDEN_ANGLE;
    path += `M${(SIZE / 2 + radius * Math.cos(angle)).toFixed(1)} ${(SIZE / 2 + radius * Math.sin(angle)).toFixed(1)}h0`;
  }
  return path;
}

class MiniMeDemo extends HTMLElement {
  private shown: Record<Panel, number> = { voice: 0, general: 0 };
  private frame = 0;

  connectedCallback(): void {
    const slider = part<HTMLInputElement>(this, 'slider');
    slider.addEventListener('input', () => this.show(Number(slider.value), !reducedMotion()));
    this.show(Number(slider.value), false);
  }

  disconnectedCallback(): void {
    cancelAnimationFrame(this.frame);
  }

  private show(index: number, animate: boolean): void {
    const mix = data.mixes[index];
    if (!mix) return;
    part(this, 'slider').setAttribute('aria-valuetext', `${mix.chat}%`);
    part(this, 'share').textContent = `${mix.chat}%`;
    part(this, 'caption').textContent = CAPTIONS[mix.chat] ?? '';
    for (const panel of PANELS) part(this, panel).textContent = whole(mix[panel]);

    cancelAnimationFrame(this.frame);
    const from = { ...this.shown };
    const paint = (progress: number) => {
      for (const panel of PANELS) {
        const count = from[panel] + (mix[panel] - from[panel]) * progress;
        this.shown[panel] = count;
        part<SVGPathElement>(this, `${panel}-dots`).setAttribute('d', dots(count));
      }
    };
    if (!animate) return paint(1);
    const start = performance.now();
    const tick = (time: number) => {
      const t = Math.min(1, Math.max(0, (time - start) / DURATION_MS));
      paint(1 - (1 - t) ** 3);
      if (t < 1) this.frame = requestAnimationFrame(tick);
    };
    this.frame = requestAnimationFrame(tick);
  }
}

if (!customElements.get('minime-demo')) customElements.define('minime-demo', MiniMeDemo);
