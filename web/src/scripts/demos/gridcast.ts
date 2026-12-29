/**
 * `<gridcast-demo>`: draw a forecast of Victoria's electricity demand, then compare it
 * with GridCast's and with what happened (docs/PLAN.md, "Demos").
 *
 * The page has the markup (GridCastDemo.astro); this draws the chart. The visitor sees the
 * day before and draws the next one, by dragging across the chart or with the arrow keys
 * on its twelve points. The real day stays hidden until they ask to compare.
 *
 * The data is bundled (tools/build_demo_data.py): nothing is fetched or sent.
 */
import data from '../../data/gridcast-demo.json';
import { axisRange, clock, halfHours, KNOT_HOURS, meanError, verdict } from './forecast.ts';
import { draw, part, setAttributes, whole } from './svg.ts';

type Day = (typeof data.days)['typical'];
const DAYS: Record<string, Day> = data.days;

const MARGIN = { top: 26, right: 10, bottom: 24, left: 46 };
const STEP = 100;
const BIG_STEP = 500;
const MW_PER_GW = 1000;

const dayName = (date: string, offset: number): string =>
  new Intl.DateTimeFormat('en-AU', { weekday: 'short', day: 'numeric', month: 'short', timeZone: 'UTC' }).format(
    new Date(Date.parse(`${date}T00:00:00Z`) + offset * 86_400_000),
  );

class GridCastDemo extends HTMLElement {
  private day!: Day;
  private range!: [number, number];
  private knots: number[] = [];
  private active = 0;
  private drawn = false;
  private revealed = false;
  private width = 0;
  private height = 0;
  private lastKnot: number | null = null;

  private svg!: SVGSVGElement;
  private line!: SVGPathElement;
  private hint!: SVGTextElement;
  private handles: SVGCircleElement[] = [];
  private cursor: SVGLineElement | null = null;

  connectedCallback(): void {
    this.svg = part<SVGSVGElement>(this, 'chart');
    this.addEventListener('change', (event) => {
      const input = event.target as HTMLInputElement;
      if (input.name === 'gridcast-day') this.start(input.value);
    });
    part(this, 'compare').addEventListener('click', () => {
      if (this.revealed) this.start();
      else this.reveal();
    });
    this.svg.addEventListener('pointerdown', (event) => this.onDown(event));
    this.svg.addEventListener('pointermove', (event) => this.onMove(event));
    for (const end of ['pointerup', 'pointercancel'] as const) {
      this.svg.addEventListener(end, () => (this.lastKnot = null));
    }
    this.svg.addEventListener('pointerleave', () => this.read(null));
    // Browsers that ignore touch-action on SVG would scroll the page instead of drawing.
    this.svg.addEventListener('touchmove', (event) => this.lastKnot !== null && event.preventDefault(), {
      passive: false,
    });

    this.start(this.querySelector<HTMLInputElement>('input[name="gridcast-day"]:checked')?.value ?? 'typical');
    if (typeof ResizeObserver === 'function') {
      new ResizeObserver(() => {
        if (Math.round(this.svg.clientWidth) !== this.width) this.render();
      }).observe(this.svg);
    }
  }

  /** Begin again, on this day or another: a flat line from the last known value. */
  private start(name?: string): void {
    if (name) {
      const day = DAYS[name];
      if (!day) return;
      this.day = day;
      this.range = axisRange(day.before);
    }
    this.knots = KNOT_HOURS.map(() => this.now);
    this.active = 0;
    this.drawn = false;
    this.revealed = false;
    part(this, 'result').textContent = '';
    part(this, 'compare').textContent = 'Compare';
    for (const name of ['key-model', 'key-range', 'numbers']) part(this, name).hidden = true;
    this.render();
  }

  private reveal(): void {
    this.revealed = true;
    const { actual, model } = this.day;
    const mine = this.forecast();
    part(this, 'result').textContent = verdict(meanError(mine, actual), meanError(model, actual));
    part(this, 'compare').textContent = 'Try again';
    for (const name of ['key-model', 'key-range', 'numbers']) part(this, name).hidden = false;

    const rows = part(this, 'rows');
    rows.replaceChildren();
    for (const hour of KNOT_HOURS) {
      const row = document.createElement('tr');
      const at = hour * 2 - 1;
      const cells = [clock(hour), ...[mine[at], model[at], actual[at]].map((mw) => whole(mw as number))];
      cells.forEach((text, i) => {
        const cell = document.createElement(i === 0 ? 'th' : 'td');
        if (i === 0) (cell as HTMLTableCellElement).scope = 'row';
        cell.textContent = text;
        row.append(cell);
      });
      rows.append(row);
    }
    this.render();
  }

  // ---------- What is on the chart ----------

  /** The last demand known when the forecast is made. */
  private get now(): number {
    return this.day.before.at(-1) as number;
  }

  private forecast(): number[] {
    return halfHours(this.now, this.knots);
  }

  /** Hours from midnight, -24 to 24, to pixels. */
  private x(hour: number): number {
    const plot = this.width - MARGIN.left - MARGIN.right;
    return MARGIN.left + ((hour + 24) / 48) * plot;
  }

  private y(mw: number): number {
    const [low, high] = this.range;
    const plot = this.height - MARGIN.top - MARGIN.bottom;
    return MARGIN.top + ((high - mw) / (high - low)) * plot;
  }

  /** A line through half-hourly values, the first at `start` hours. */
  private path(values: readonly number[], start: number): string {
    return values
      .map((mw, i) => `${i ? 'L' : 'M'}${this.x(start + i / 2).toFixed(1)} ${this.y(mw).toFixed(1)}`)
      .join('');
  }

  private render(): void {
    const focused = this.handles.some((handle) => handle === document.activeElement);
    this.width = Math.round(this.svg.clientWidth) || 640;
    this.height = Math.round(this.svg.clientHeight) || 320;
    const { svg, width, height, day } = this;
    const [low, high] = this.range;
    svg.replaceChildren();
    this.handles = [];
    this.cursor = null;
    setAttributes(svg, { viewBox: `0 0 ${width} ${height}` });
    svg.classList.toggle('is-revealed', this.revealed);

    const bottom = height - MARGIN.bottom;
    const back = draw(svg, 'g', { 'aria-hidden': 'true' });
    draw(back, 'rect', {
      class: 'gc-pad',
      x: this.x(0),
      y: MARGIN.top,
      width: this.x(24) - this.x(0),
      height: bottom - MARGIN.top,
    });
    for (let mw = low; mw <= high; mw += MW_PER_GW) {
      draw(back, 'line', { class: 'gc-grid', x1: MARGIN.left, x2: width - MARGIN.right, y1: this.y(mw), y2: this.y(mw) });
      if ((mw - low) % (2 * MW_PER_GW) === 0) {
        draw(back, 'text', { class: 'gc-tick', x: MARGIN.left - 6, y: this.y(mw) + 4, 'text-anchor': 'end' }, `${mw / MW_PER_GW} GW`);
      }
    }
    // On a phone there is room for noon and midnight only.
    const every = width < 480 ? 12 : 6;
    for (let hour = every - 24; hour < 24; hour += every) {
      draw(back, 'text', { class: 'gc-tick', x: this.x(hour), y: height - 7, 'text-anchor': 'middle' }, clock(hour));
    }
    for (const offset of [-1, 0]) {
      draw(back, 'text', { class: 'gc-day', x: this.x(offset * 24 + 12), y: 15, 'text-anchor': 'middle' }, dayName(day.date, offset));
    }

    if (this.revealed) {
      const truth = draw(back, 'g', { class: 'gc-truth' });
      const upper = this.path([this.now, ...day.high], 0);
      const lower = day.low.map((mw, i) => `L${this.x((i + 1) / 2).toFixed(1)} ${this.y(mw).toFixed(1)}`).reverse();
      draw(truth, 'path', { class: 'gc-range', d: `${upper}${lower.join('')}Z` });
      draw(truth, 'path', { class: 'gc-line gc-line--model', d: this.path([this.now, ...day.model], 0) });
      draw(truth, 'path', { class: 'gc-line gc-line--real', d: this.path([this.now, ...day.actual], 0) });
    }
    draw(back, 'path', { class: 'gc-line gc-line--real', d: this.path(day.before, -23.5) });
    this.line = draw(back, 'path', { class: 'gc-line gc-line--you', d: '' });
    this.hint = draw(back, 'text', { class: 'gc-hint', x: this.x(12), y: MARGIN.top + 24, 'text-anchor': 'middle' }, 'Draw here');

    if (!this.revealed) this.renderHandles();
    this.update();
    if (focused) this.handles[this.active]?.focus();
  }

  private renderHandles(): void {
    const [low, high] = this.range;
    KNOT_HOURS.forEach((hour, i) => {
      const handle = draw(this.svg, 'circle', {
        class: 'gc-handle',
        r: 5,
        cx: this.x(hour),
        role: 'slider',
        'aria-orientation': 'vertical',
        'aria-label': `Your forecast at ${clock(hour)}`,
        'aria-valuemin': low,
        'aria-valuemax': high,
      });
      handle.addEventListener('keydown', (event) => this.onKey(event));
      handle.addEventListener('focus', () => {
        this.active = i;
        this.update();
      });
      this.handles.push(handle);
    });
  }

  /** Redraw what changes while drawing. */
  private update(): void {
    this.line.setAttribute('d', this.path([this.now, ...this.forecast()], 0));
    this.line.classList.toggle('is-draft', !this.drawn);
    this.hint.toggleAttribute('hidden', this.drawn || this.revealed);
    this.handles.forEach((handle, i) => {
      const mw = this.knots[i] as number;
      setAttributes(handle, {
        cy: this.y(mw),
        tabindex: i === this.active ? 0 : -1,
        'aria-valuenow': Math.round(mw),
        'aria-valuetext': `${whole(mw)} megawatts`,
      });
    });
  }

  private set(knot: number, mw: number): void {
    const [low, high] = this.range;
    this.knots[knot] = Math.min(high, Math.max(low, mw));
    this.drawn = true;
  }

  // ---------- Pointer and keyboard ----------

  /** Where the pointer is, in hours from midnight and megawatts. */
  private locate(event: PointerEvent): { hour: number; mw: number } {
    const box = this.svg.getBoundingClientRect();
    const [low, high] = this.range;
    const plotWidth = this.width - MARGIN.left - MARGIN.right;
    const plotHeight = this.height - MARGIN.top - MARGIN.bottom;
    return {
      hour: ((event.clientX - box.left - MARGIN.left) / plotWidth) * 48 - 24,
      mw: high - ((event.clientY - box.top - MARGIN.top) / plotHeight) * (high - low),
    };
  }

  private onDown(event: PointerEvent): void {
    if (this.revealed) return this.read(this.locate(event).hour);
    const { hour, mw } = this.locate(event);
    if (event.button !== 0 || hour < 0) return;
    event.preventDefault();
    this.svg.setPointerCapture?.(event.pointerId);
    this.lastKnot = nearestKnot(hour);
    this.set(this.lastKnot, mw);
    this.update();
  }

  private onMove(event: PointerEvent): void {
    const { hour, mw } = this.locate(event);
    if (this.revealed) return this.read(hour);
    if (this.lastKnot === null) return;
    // A fast drag skips points: fill in the ones it passed.
    const from = this.lastKnot;
    const to = nearestKnot(hour);
    const start = this.knots[from] as number;
    const steps = Math.abs(to - from);
    for (let i = 1; i < steps; i += 1) {
      this.set(from + Math.sign(to - from) * i, start + ((mw - start) * i) / steps);
    }
    this.set(to, mw);
    this.lastKnot = to;
    this.update();
  }

  private onKey(event: KeyboardEvent): void {
    const change = { ArrowUp: STEP, ArrowDown: -STEP, PageUp: BIG_STEP, PageDown: -BIG_STEP }[event.key];
    const move = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (change !== undefined) {
      this.set(this.active, (this.knots[this.active] as number) + change);
      this.update();
    } else if (move !== undefined) {
      this.handles[this.active + move]?.focus();
    } else {
      return;
    }
    event.preventDefault();
  }

  /** After comparing: every line's value at one time, in the key under the chart. */
  private read(hour: number | null): void {
    const i = hour === null || hour < 0.25 || !this.revealed ? null : Math.min(47, Math.round(hour * 2) - 1);
    this.cursor?.remove();
    this.cursor = null;
    const show = (name: string, value: string) => (part(this, name).textContent = value);
    if (i === null) {
      for (const name of ['read-real', 'read-you', 'read-model', 'read-range']) show(name, '');
      return;
    }
    const x = this.x((i + 1) / 2);
    this.cursor = draw(this.svg, 'line', {
      class: 'gc-cursor',
      x1: x,
      x2: x,
      y1: MARGIN.top,
      y2: this.height - MARGIN.bottom,
    });
    const at = (values: readonly number[]) => whole(values[i] as number);
    show('read-real', at(this.day.actual));
    show('read-you', at(this.forecast()));
    show('read-model', at(this.day.model));
    show('read-range', `${at(this.day.low)}–${at(this.day.high)}`);
  }
}

function nearestKnot(hour: number): number {
  return Math.min(KNOT_HOURS.length - 1, Math.max(0, Math.round(hour / 2) - 1));
}

if (!customElements.get('gridcast-demo')) customElements.define('gridcast-demo', GridCastDemo);
