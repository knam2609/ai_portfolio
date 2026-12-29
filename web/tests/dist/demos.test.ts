// @vitest-environment happy-dom
/**
 * The demos' scripts against the markup in the built pages (run `npm run build` first), so
 * the two can't drift apart. The numbers they show must be the ones in src/data/.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { beforeEach, describe, expect, it, vi } from 'vitest';

import edger from '../../src/data/edge-royale-demo.json';
import gridcast from '../../src/data/gridcast-demo.json';
import minime from '../../src/data/minime-demo.json';
import { modelRun } from '../../src/lib/vn-index.ts';
import { dots } from '../../src/scripts/demos/minime.ts';
import { PAIRS } from '../../src/scripts/demos/thesis.ts';
import { places } from '../../src/scripts/demos/vn-index.ts';
import '../../src/scripts/demos/dinetext.ts';
import '../../src/scripts/demos/edge-royale.ts';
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
const writeup = (slug: string) => readFileSync(join(WEB, '../knowledge/projects', `${slug}.md`), 'utf8');

function choose(value: string): void {
  const input = q<HTMLInputElement>(`.demo input[value="${value}"]`);
  input.checked = true;
  input.dispatchEvent(new Event('change', { bubbles: true }));
}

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

describe('edge_royale: the old Edger and the new one', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true }));
    open('edge-royale');
  });

  const drawn = (name: string) => ref(`${name}-squares`).getAttribute('d')?.match(/M/g)?.length;

  it('draws every game, won or lost, for each version', () => {
    for (const version of ['old', 'new', 'old'] as const) {
      choose(version);
      const won = edger.wins[version];
      expect([textOf('won'), textOf('lost')]).toEqual([String(won), String(edger.games - won)]);
      expect([drawn('won'), drawn('lost')]).toEqual([won, edger.games - won]);
      expect(textOf('caption')).toMatch(new RegExp(`^It won ${won} of ${edger.games}\\b`));
    }
  });

  it('opens on the old one, and says nothing the page does not', () => {
    expect(textOf('won')).toBe(String(edger.wins.old));
    expect(q<HTMLInputElement>('.demo input[value="old"]').hasAttribute('checked')).toBe(true);
    const page = writeup('edge-royale');
    expect(page).toContain('selected from 12 independent training runs by a rule frozen in advance');
    expect(page).toContain('one attempt at the full evaluation');
  });
});

describe('VN-Index: judge the models three ways', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true }));
    open('vn-index');
  });

  const { date, results } = modelRun(writeup('vn-index'));
  const rows = () =>
    all('.vn-row').map((row) => ['.vn-rank', '.vn-model', '.vn-value'].map((part) => row.querySelector(part)?.textContent));
  const baseline = 'Exponential smoothing (the simple baseline)';

  it('ranks them by the chosen measure, whatever was chosen before', () => {
    const byPrice = [['1', 'NeuralProphet', '20.6'], ['2', baseline, '22.5'], ['3', 'LSTM', '23.1'], ['4', 'Transformer', '27.0']];
    expect(rows()).toEqual(byPrice);
    // The baseline and the Transformer tie: both are first, and in the table's order.
    const byDirection = [['1', baseline, '61%'], ['1', 'Transformer', '61%'], ['3', 'LSTM', '56%'], ['4', 'NeuralProphet', '33%']];
    choose('direction');
    expect(rows()).toEqual(byDirection);
    choose('rmse');
    expect(rows()).toEqual([['1', 'NeuralProphet', '24.5'], ['2', baseline, '26.4'], ['3', 'LSTM', '34.9'], ['4', 'Transformer', '46.0']]);
    choose('direction');
    expect(rows()).toEqual(byDirection);
    choose('mae');
    expect(rows()).toEqual(byPrice);
  });

  it("settles a tie by the table's order, not by the last ranking", () => {
    (all('.vn-row').find((row) => row.textContent?.includes('Transformer')) as HTMLElement).dataset.mae = '1';
    choose('mae');
    expect(rows()[0]?.[1]).toBe('Transformer');
    choose('direction');
    expect(rows().slice(0, 2).map((row) => row[1])).toEqual([baseline, 'Transformer']);
  });

  it('draws each bar to scale, and says which way is better', () => {
    const widths = () => all('.vn-bar').map((bar) => Number.parseFloat(bar.style.width));
    expect(widths()[3]).toBe(100);
    expect(widths()[0]).toBeCloseTo((100 * 20.6) / 27, 3);
    expect(textOf('scale')).toMatch(/Shorter is better/);
    choose('direction');
    expect(widths()).toEqual([61, 61, 56, 33]);
    expect(textOf('scale')).toMatch(/Longer is better/);
  });

  it('has numbers that say what the captions say', () => {
    const place = (metric: 'mae' | 'rmse' | 'direction') => {
      const ranks = places(results.map((r) => r[metric]), metric === 'direction');
      return Object.fromEntries(results.map((r, i) => [r.model, ranks[i]]));
    };
    const of = (model: string) => results.find((r) => r.model === model) as (typeof results)[number];
    const [smooth, lstm, transformer] = [of('Exponential smoothing'), of('LSTM'), of('Transformer')];
    expect(textOf('caption')).toBe('NeuralProphet wins, but the other two deep models lose to the simple baseline.');
    expect(place('mae')).toMatchObject({ NeuralProphet: 1, 'Exponential smoothing': 2 });
    choose('rmse');
    expect(textOf('caption')).toBe('NeuralProphet still wins. The other two fall further behind the baseline.');
    expect(place('rmse')).toMatchObject({ NeuralProphet: 1, 'Exponential smoothing': 2 });
    for (const model of [lstm, transformer]) expect(model.rmse - smooth.rmse).toBeGreaterThan(model.mae - smooth.mae);
    choose('direction');
    expect(textOf('caption')).toBe('NeuralProphet drops to last, and the baseline ties for first.');
    expect(place('direction')).toEqual({ 'Exponential smoothing': 1, Transformer: 1, LSTM: 3, NeuralProphet: 4 });
  });

  it('dates the run', () => {
    expect(q('.demo__note').textContent).toContain(date);
  });
});

describe('the thesis: label two claims', () => {
  beforeEach(() => open('thesis-eval'));

  const labels = () => all<HTMLButtonElement>('.th-label');
  const pick = (value: string) => q<HTMLButtonElement>(`.th-label[value="${value}"]`).click();

  it("offers the six labels of the thesis's page, each the answer to one pair", () => {
    const names = labels().map((label) => label.querySelector('strong')?.textContent ?? '');
    expect(names).toHaveLength(6);
    for (const name of names) expect(writeup('thesis-eval')).toContain(`- **${name}:**`);
    expect(PAIRS.map((pair) => pair.label).sort()).toEqual(labels().map((label) => label.value).sort());
  });

  it('says the papers are made up', () => {
    expect(q('.demo__lede').textContent).toMatch(/made-up papers/);
  });

  it('marks the answer, explains it, and keeps score to the end', () => {
    PAIRS.forEach((pair, i) => {
      expect(textOf('count')).toBe(`${i + 1} of 6`);
      expect([textOf('question'), textOf('a'), textOf('b')]).toEqual([pair.question, pair.a, pair.b]);
      expect(textOf('result')).toBe('');
      expect(ref('next').hidden).toBe(true);
      // Miss the first one only.
      const wrong = labels().find((label) => label.value !== pair.label)?.value as string;
      pick(i === 0 ? wrong : pair.label);
      expect(textOf('result')).toMatch(i === 0 ? /^Not quite: / : /^Yes: /);
      expect(textOf('result')).toContain(pair.why);
      expect(all('.is-right').map((label) => (label as HTMLButtonElement).value)).toEqual([pair.label]);
      expect(all('.is-wrong').map((label) => (label as HTMLButtonElement).value)).toEqual(i === 0 ? [wrong] : []);
      expect(labels().every((label) => label.disabled)).toBe(true);
      expect(document.activeElement).toBe(ref('next'));
      if (i < PAIRS.length - 1) ref('next').click();
    });
    expect(textOf('result')).toMatch(/You got 5 of 6\.$/);

    ref('next').click();
    expect(textOf('count')).toBe('1 of 6');
    expect(all('.is-right, .is-wrong')).toEqual([]);
    expect(document.activeElement).toBe(labels()[0]);
    PAIRS.forEach((pair, i) => {
      pick(pair.label);
      if (i < PAIRS.length - 1) ref('next').click();
    });
    expect(textOf('result')).toMatch(/You got 6 of 6\.$/);
  });
});

describe('DineText: join, stay or leave', () => {
  beforeEach(() => open('dinetext'));

  const press = (label: string) => {
    const found = all<HTMLButtonElement>('.dt-phone button').find((button) => button.textContent === label);
    if (!found) throw new Error(`no "${label}" on the phone: ${ref('phone').textContent}`);
    found.click();
  };
  const submit = (name?: string) => {
    if (name !== undefined) q<HTMLInputElement>('.dt-phone input').value = name;
    q('.dt-phone form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
  };
  const join = (name?: string) => {
    press('Scan the code');
    submit(name);
  };
  const subscribers = () => all('[data-ref="subscribers"] li').map((li) => li.textContent?.replace(/\s+/g, ' ').trim());
  const others = ['Casey +61******110', 'Sam +61******157'];

  it('sends the scheduled text to someone who stays, with their name', () => {
    expect(subscribers()).toEqual(others);
    join();
    expect(subscribers()).toEqual(['Alex +61******156', ...others]);
    expect(q('.dt-text p').textContent).toBe("Hi Alex! Welcome to Demo Diner's DineText Rewards 🎉");
    expect(textOf('status')).toBe('Tuesday, 4 pm');
    press('Skip to Tuesday');
    expect(q('.dt-text p').textContent).toBe(`Hi Alex,\n\n${textOf('message')}`);
    expect(textOf('status')).toBe('Sent to 3');
    press('Unsubscribe here');
    expect(subscribers()).toEqual(others);
    expect(textOf('result')).toMatch(/next text won't reach you/);
  });

  it('sends nothing to someone who left after it was scheduled', () => {
    join();
    press('Unsubscribe here');
    expect(subscribers()).toEqual(others);
    press('Skip to Tuesday');
    expect(q('.dt-text')).toBeNull();
    expect(ref('phone').textContent).toContain('No new messages');
    expect(textOf('status')).toBe('Sent to 2');
    expect(textOf('result')).toMatch(/consent is checked again/);
  });

  it('starts again from the poster, and remembers the name for the next try', () => {
    join('Robin');
    press('Skip to Tuesday');
    press('Start again');
    expect(subscribers()).toEqual(others);
    expect([textOf('status'), textOf('result')]).toEqual(['Tuesday, 4 pm', '']);
    press('Scan the code');
    expect(q<HTMLInputElement>('.dt-phone input').value).toBe('Robin');
  });

  it('shows a typed name as text, and never joins without one', () => {
    join('   ');
    expect(subscribers()).toEqual(others);
    const name = '<img src=x>';
    submit(name);
    expect(subscribers()[0]).toBe(`${name} +61******156`);
    expect(q('.dt img')).toBeNull();
  });

  it('keeps the focus in the phone from step to step', () => {
    const steps = [() => press('Scan the code'), () => submit(), () => press('Skip to Tuesday'), () => press('Start again')];
    for (const step of steps) {
      step();
      expect(document.activeElement).toBe(ref('phone'));
      (document.activeElement as HTMLElement).blur();
    }
  });

  it('shows staff only the last three digits of a number', () => {
    join();
    expect(q('.dt-desk').textContent).not.toMatch(/\d{4}|\d \d/);
    expect(writeup('dinetext')).toContain('only the last three digits');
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
    expect(found).toEqual({
      dinetext: ['DineText'],
      'edge-royale': ['EdgeRoyale'],
      gridcast: ['GridCast'],
      minime: ['MiniMe'],
      'thesis-eval': ['Thesis'],
      'vn-index': ['VnIndex'],
    });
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
