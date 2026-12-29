// @vitest-environment happy-dom
/**
 * The demos' scripts against the markup in the built pages (run `npm run build` first), so
 * the two can't drift apart. The numbers they show must be the ones in src/data/.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { beforeEach, describe, expect, it, vi } from 'vitest';

import gridcast from '../../src/data/gridcast-demo.json';
import minime from '../../src/data/minime-demo.json';
import { dots } from '../../src/scripts/demos/minime.ts';
import '../../src/scripts/demos/gridcast.ts';

const WEB = join(import.meta.dirname, '../..');
const html = (slug: string) => readFileSync(join(WEB, 'dist/projects', slug, 'index.html'), 'utf8');

/**
 * Put a built page's <main> in the document; its custom elements start by themselves. As in
 * a browser, where module scripts wait for the whole page, the markup is complete by then.
 */
function open(slug: string): void {
  const markup = /<main[\s\S]*<\/main>/.exec(html(slug))?.[0].replace(/<script[^>]*><\/script>/g, '') ?? '';
  const page = new DOMParser().parseFromString(markup, 'text/html');
  document.body.replaceChildren(document.importNode(page.querySelector('main') as Element, true));
}

const q = <T extends Element = HTMLElement>(selector: string) => document.querySelector(selector) as T;
const all = <T extends Element = HTMLElement>(selector: string) => [...document.querySelectorAll<T>(selector)];
const ref = (name: string) => q(`[data-ref="${name}"]`);
const textOf = (name: string) => ref(name).textContent?.trim();

describe('GridCast: draw a forecast', () => {
  beforeEach(() => open('gridcast'));

  const handles = () => all<SVGCircleElement>('.gc-handle');
  const values = () => handles().map((h) => Number(h.getAttribute('aria-valuenow')));
  const press = (key: string) => {
    document.activeElement?.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
  };
  /** With no layout, the chart is 640 by 320 at the page's corner: these are its pixels. */
  const pointer = (type: string, x: number, y: number) =>
    ref('chart').dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, button: 0, bubbles: true, cancelable: true }));
  const x = (hour: number) => 46 + ((hour + 24) / 48) * (640 - 46 - 10);

  it('starts flat, and keeps the real day out of sight until asked', () => {
    const last = gridcast.days.typical.before.at(-1);
    expect(values()).toEqual(Array(12).fill(last));
    expect(q('.gc-truth')).toBeNull();
    expect(all('.gc-line--real')).toHaveLength(1);
    expect(ref('key-model').hidden).toBe(true);
    expect(textOf('rows')).toBe('');
  });

  it('compares with the model and the real day, then starts again', () => {
    ref('compare').click();
    // Both figures were also computed straight from the snapshot, outside this code.
    expect(textOf('result')).toBe('GridCast wins: 316 MW off on average. You were 549 MW off.');
    expect(q('.gc-truth .gc-line--model')).not.toBeNull();
    expect(handles()).toHaveLength(0);
    const rows = all('[data-ref="rows"] tr').map((row) => [...row.children].map((cell) => cell.textContent));
    expect(rows).toHaveLength(12);
    const { model, actual, before } = gridcast.days.typical;
    const mw = (n: number | undefined) => (n ?? NaN).toLocaleString('en-AU');
    expect(rows[2]).toEqual(['6 am', mw(before.at(-1)), mw(model[11]), mw(actual[11])]);

    ref('compare').click();
    expect(textOf('result')).toBe('');
    expect(q('.gc-truth')).toBeNull();
    expect(handles()).toHaveLength(12);
  });

  it('draws by dragging, filling in the points a fast drag skips', () => {
    const top = 26;
    pointer('pointerdown', x(2), top);
    pointer('pointermove', x(10), top);
    pointer('pointerup', x(10), top);
    pointer('pointermove', x(24), top);
    const last = gridcast.days.typical.before.at(-1);
    expect(values()).toEqual([...Array(5).fill(8000), ...Array(7).fill(last)]);
  });

  it('keeps the line on the chart, and the day before out of reach', () => {
    pointer('pointerdown', x(-6), 100);
    pointer('pointermove', x(6), 100);
    expect(new Set(values()).size).toBe(1);
    pointer('pointerdown', x(24), 5000);
    expect(values().at(-1)).toBe(2000);
  });

  it('works from the keyboard, as one tab stop', () => {
    expect(handles().map((h) => h.getAttribute('tabindex'))).toEqual(['0', ...Array(11).fill('-1')]);
    handles()[0]?.focus();
    const [start] = values() as [number];
    press('ArrowUp');
    press('ArrowRight');
    press('PageDown');
    expect(values().slice(0, 3)).toEqual([start + 100, start - 500, start]);
    expect(document.activeElement?.getAttribute('aria-label')).toBe('Your forecast at 4 am');
    expect(handles()[1]?.getAttribute('tabindex')).toBe('0');
    expect(handles()[1]?.getAttribute('aria-valuetext')).toBe(`${(start - 500).toLocaleString('en-AU')} megawatts`);
  });

  it('offers every day it has data for', () => {
    const inputs = all<HTMLInputElement>('input[name="gridcast-day"]');
    expect(inputs.map((input) => input.value)).toEqual(Object.keys(gridcast.days));
    for (const input of inputs) {
      input.checked = true;
      input.dispatchEvent(new Event('change', { bubbles: true }));
      const day = gridcast.days[input.value as keyof typeof gridcast.days];
      expect(values()[0], input.value).toBe(day.before.at(-1));
      ref('compare').click();
      expect(textOf('result'), input.value).toMatch(/GridCast/);
    }
  });

  it('credits the data sources', () => {
    expect(q('.demo__note').textContent).toMatch(/© AEMO.*Open-Meteo.*CC BY 4\.0/s);
  });
});

describe('MiniMe: choose the training mix', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true })); // reduced motion: no animation
    open('minime');
  });

  it('shows each mix the study trained', () => {
    const slider = ref('slider') as HTMLInputElement;
    expect(slider.max).toBe(String(minime.mixes.length - 1));
    const captions = new Set<string | undefined>();
    minime.mixes.forEach((mix, i) => {
      slider.value = String(i);
      slider.dispatchEvent(new Event('input'));
      expect(textOf('share')).toBe(`${mix.chat}%`);
      expect(slider.getAttribute('aria-valuetext')).toBe(`${mix.chat}%`);
      for (const panel of ['voice', 'general'] as const) {
        const count = Math.round(mix[panel]);
        expect(textOf(panel)).toBe(count.toLocaleString('en-AU'));
        expect(ref(`${panel}-dots`).getAttribute('d')?.match(/M/g)).toHaveLength(count);
      }
      captions.add(textOf('caption'));
    });
    expect(captions.size).toBe(minime.mixes.length);
    expect(captions).not.toContain('');
  });

  it('has data that says what the captions say', () => {
    const [none, quarter, half, only] = minime.mixes as [Mix, Mix, Mix, Mix];
    expect(none.voice).toBeGreaterThan(20 * quarter.voice);
    expect(half.voice).toBe(Math.min(...minime.mixes.map((mix) => mix.voice)));
    expect(half.general).toBeGreaterThan(quarter.general);
    expect(only.voice).toBeGreaterThan(half.voice);
    expect(only.general).toBeGreaterThan(half.general);
  });

  it('keeps every dot inside the picture', () => {
    const most = Math.max(...minime.mixes.flatMap((mix) => [mix.voice, mix.general]));
    for (const [, cx, cy] of dots(most).matchAll(/M([\d.-]+) ([\d.-]+)/g)) {
      expect(Math.hypot(Number(cx) - 160, Number(cy) - 160)).toBeLessThan(158);
    }
  });
});

type Mix = (typeof minime.mixes)[number];

describe('Briefly: the phone', () => {
  beforeEach(() => open('briefly'));

  it('has one screen for each tab, in the same order, and opens on the cover', () => {
    const tabs = all<HTMLInputElement>('.phone__tab');
    const screens = all<HTMLImageElement>('.phone__screens > img');
    expect(tabs.map((tab) => tab.getAttribute('aria-label'))).toEqual(['Today', 'Chat', 'Memory', 'Settings']);
    tabs.forEach((tab, i) => {
      expect(screens[i]?.alt).toMatch(new RegExp(`^The ${tab.getAttribute('aria-label')} tab`));
      expect(tab.hasAttribute('checked')).toBe(screens[i]?.classList.contains('cover-briefly'));
    });
    expect(screens).toHaveLength(4);
  });
});

describe('demo scripts', () => {
  it('load only on their own pages', () => {
    const scripts = (page: string) => [...page.matchAll(/<script[^>]+src="[^"]*\/(\w+)Demo\./g)].map((m) => m[1]);
    const found = Object.fromEntries(
      readdirSync(join(WEB, 'dist/projects'), { withFileTypes: true })
        .filter((entry) => entry.isDirectory())
        .map(({ name }) => [name, scripts(html(name))])
        .filter(([, names]) => (names as string[]).length > 0),
    );
    expect(found).toEqual({ gridcast: ['GridCast'], minime: ['MiniMe'] });
  });

  it('fetch, send and store nothing', () => {
    const dir = join(WEB, 'src/scripts/demos');
    for (const file of readdirSync(dir)) {
      expect(readFileSync(join(dir, file), 'utf8'), file).not.toMatch(
        /\bfetch\s*\(|XMLHttpRequest|WebSocket|EventSource|sendBeacon|localStorage|sessionStorage|document\.cookie/,
      );
    }
  });
});
