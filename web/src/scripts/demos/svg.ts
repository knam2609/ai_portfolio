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

const NUMBER = new Intl.NumberFormat('en-AU', { maximumFractionDigits: 0 });
export const whole = (value: number): string => NUMBER.format(value);
