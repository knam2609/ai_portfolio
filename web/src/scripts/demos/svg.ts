/** Small helpers the demos share. */
const SVG = 'http://www.w3.org/2000/svg';

type Attributes = Record<string, string | number>;

export function setAttributes(node: Element, attributes: Attributes): void {
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, String(value));
}

/** Create an SVG element inside `parent`. Text goes in as a text node, never as markup. */
export function draw<K extends keyof SVGElementTagNameMap>(
  parent: Element,
  tag: K,
  attributes: Attributes = {},
  text?: string,
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(SVG, tag);
  setAttributes(node, attributes);
  if (text !== undefined) node.textContent = text;
  parent.append(node);
  return node;
}

/** The element's part with this `data-ref`; the built markup always has it (tests/dist). */
export function part<T extends Element = HTMLElement>(root: Element, name: string): T {
  const node = root.querySelector<T>(`[data-ref="${name}"]`);
  if (!node) throw new Error(`missing data-ref="${name}"`);
  return node;
}

export const reducedMotion = (): boolean =>
  typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;

/**
 * Call `paint` with the progress of an animation, from 0 to 1 and easing out. With reduced
 * motion it goes straight to 1. Returns a function that stops it.
 */
export function animate(durationMs: number, paint: (progress: number) => void): () => void {
  if (reducedMotion()) {
    paint(1);
    return () => {};
  }
  const start = performance.now();
  let frame = requestAnimationFrame(function tick(time) {
    const t = Math.min(1, Math.max(0, (time - start) / durationMs));
    paint(1 - (1 - t) ** 3);
    if (t < 1) frame = requestAnimationFrame(tick);
  });
  return () => cancelAnimationFrame(frame);
}

const NUMBER = new Intl.NumberFormat('en-AU', { maximumFractionDigits: 0 });
export const whole = (value: number): string => NUMBER.format(value);
