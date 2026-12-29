/**
 * `<dinetext-demo>`: DineText from the customer's side (docs/PLAN.md, "Demos").
 *
 * Scan, join, then stay or unsubscribe before the scheduled text goes out. The texts and
 * the masked number have the app's own format; its code checks (one to join, one to leave)
 * are left out. The visitor's name goes into text nodes only, and nowhere else: nothing is
 * fetched, sent or stored.
 */
import { draw, part } from './svg.ts';

const RESTAURANT = 'Demo Diner';
const MESSAGE = 'Half-price dumplings tonight from 5pm!';
/** A number reserved for fiction, and what the staff see of it. */
const NUMBER = '0491 570 156';
const MASKED = '+61******156';

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, ...children: (Node | string)[]): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children);
  return node;
}

function button(label: string, className: string, onClick: () => void): HTMLButtonElement {
  const node = el('button', className, label);
  node.type = 'button';
  node.addEventListener('click', onClick);
  return node;
}

/** A drawing that looks like a QR code. It holds nothing, so there is nothing to scan. */
function code(): HTMLElement {
  const box = el('div', 'dt-code');
  const svg = draw(box, 'svg', { viewBox: '0 0 21 21', 'aria-hidden': 'true' });
  for (const [x, y] of [[0, 0], [14, 0], [0, 14]] as const) {
    draw(svg, 'path', { d: `M${x} ${y}h7v7h-7zm1 1v5h5v-5zm1 1h3v3h-3z`, 'fill-rule': 'evenodd' });
  }
  let modules = '';
  for (let i = 0; i < 21 * 21; i += 1) {
    const [x, y] = [i % 21, Math.floor(i / 21)];
    const corner = (x < 8 && y < 8) || (x > 12 && y < 8) || (x < 8 && y > 12);
    if (!corner && (x * 7 + y * 5 + x * y * 3) % 11 < 5) modules += `M${x} ${y}h1v1h-1z`;
  }
  draw(svg, 'path', { d: modules });
  return box;
}

class DineTextDemo extends HTMLElement {
  private name = '';
  private row: HTMLElement | undefined;

  connectedCallback(): void {
    part(this, 'message').textContent = MESSAGE;
    this.poster();
  }

  /** The poster on the restaurant's table. */
  private poster(): void {
    this.row?.remove();
    this.status('Tuesday, 4 pm', false);
    this.say('');
    this.phone(
      el('p', 'dt-restaurant', RESTAURANT),
      code(),
      button('Scan the code', 'button button--primary', () => this.turn(() => this.form())),
    );
  }

  private form(): void {
    const input = el('input', 'dt-input');
    Object.assign(input, { type: 'text', value: this.name || 'Alex', maxLength: 20, required: true, autocomplete: 'off' });
    const join = el('button', 'button button--primary', 'Join now');
    const form = el(
      'form',
      'dt-form',
      el('label', '', 'Your name', input),
      el('p', 'dt-fixed', 'Phone number ', el('strong', '', NUMBER)),
      join,
    );
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const name = input.value.trim();
      if (name) this.turn(() => this.join(name));
    });
    this.phone(el('p', 'dt-restaurant', RESTAURANT), form);
  }

  private join(name: string): void {
    this.name = name;
    this.row = el('li', 'dt-new', el('span', '', name), ' ', el('span', 'dt-number', MASKED));
    part(this, 'subscribers').prepend(this.row);
    this.say("You're on the list. Staff see only the last three digits of your number.");
    this.phone(
      this.text(`Hi ${name}! Welcome to ${RESTAURANT}'s DineText Rewards 🎉`, () => this.leave(false)),
      this.skip(true),
    );
  }

  /** Before the scheduled text goes out, or after. */
  private leave(sent: boolean): void {
    this.row?.remove();
    this.say(sent ? "You're off the list, so the next text won't reach you." : "You're off the list, but the text was already scheduled.");
    this.phone(el('p', 'dt-notice', "You've been unsubscribed"), sent ? this.again() : this.skip(false));
  }

  private send(subscribed: boolean): void {
    this.status(`Sent to ${part(this, 'subscribers').children.length}`, true);
    this.say(
      subscribed
        ? 'Your name was added as the text went out.'
        : 'No text for you: consent is checked again when a message is sent.',
    );
    this.phone(
      el('p', 'dt-time', 'Tuesday, 4 pm'),
      subscribed ? this.text(`Hi ${this.name},\n\n${MESSAGE}`, () => this.leave(true)) : el('p', 'dt-notice', 'No new messages'),
      this.again(),
    );
  }

  private again(): HTMLButtonElement {
    return button('Start again', 'button', () => this.turn(() => this.poster()));
  }

  private skip(subscribed: boolean): HTMLButtonElement {
    return button('Skip to Tuesday', 'button button--primary', () => this.turn(() => this.send(subscribed)));
  }

  /** A text message. Each one ends with the link to unsubscribe. */
  private text(body: string, unsubscribe: () => void): HTMLElement {
    return el('div', 'dt-text', el('p', '', body), button('Unsubscribe here', 'dt-unsubscribe', () => this.turn(unsubscribe)));
  }

  private status(text: string, sent: boolean): void {
    part(this, 'status').textContent = text;
    part(this, 'status').classList.toggle('is-sent', sent);
  }

  private say(text: string): void {
    part(this, 'result').textContent = text;
  }

  private phone(...children: Node[]): void {
    part(this, 'phone').replaceChildren(...children);
  }

  /** Go to the next step. The pressed button is replaced, so the focus moves to the phone. */
  private turn(step: () => void): void {
    step();
    part(this, 'phone').focus({ preventScroll: true });
  }
}

if (!customElements.get('dinetext-demo')) customElements.define('dinetext-demo', DineTextDemo);
