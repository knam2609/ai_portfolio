/**
 * `<chat-widget>`: the chat panel (docs/PLAN.md, "Chat widget").
 *
 * The panel's markup is rendered at build time (ChatWidget.astro); this element adds
 * the behaviour:
 * 1. Opening the panel checks `/healthz`. If the API or the model is down, the panel
 *    shows the static FAQ that was built into the page.
 * 2. Otherwise Turnstile runs, and its token is exchanged for a session token, kept in
 *    memory only (no cookies, no storage).
 * 3. Each question is POSTed to `/v1/chat` and the SSE answer is shown as it streams.
 *
 * A question asked elsewhere on the page (`[data-ask-form]`, `[data-ask]`) opens the
 * panel and waits in its input until steps 1 and 2 are done.
 *
 * Security (AGENTS.md rule 5): everything from the network is shown with `textContent`
 * on created nodes. Nothing here parses HTML. Source links go through `links.ts`, which
 * accepts only this site's own pages. Requests send no cookies (`credentials: "omit"`).
 */
import { parseKnownPages, sourceLinks, type KnownPages } from './links.ts';
import { readSse, type SseEvent } from './sse.ts';
import { loadTurnstile, type TurnstileApi } from './turnstile.ts';

type Phase = 'idle' | 'checking' | 'offline' | 'verifying' | 'ready' | 'busy' | 'limit';

interface Session {
  token: string;
  /** ms since epoch; refreshed a little early so a question never races the expiry. */
  expiresAt: number;
  left: number;
}

const HEALTH_TIMEOUT_MS = 5_000;
const SESSION_MARGIN_MS = 30_000;
const MAX_QUESTION = 1000;
/** Space left above the question when the log stops following an answer. */
const TURN_GAP_PX = 12;

/** The widget's own wording for API errors, by the API's `error` code. */
const ERROR_TEXT: Record<string, string> = {
  bad_request: 'That question could not be sent. Please keep it under 1,000 characters.',
  busy: 'Please wait for the current answer to finish.',
  rate_limited: 'Too many questions in a short time. Please wait a moment and try again.',
  overloaded: 'The assistant is busy right now. Please try again in a minute.',
  timeout: 'The assistant took too long. Please try again.',
  unavailable: 'The assistant is unavailable right now. Please try again shortly.',
  internal: 'Something went wrong. Please try again.',
};
/** Errors that ask the visitor to wait: a waiting question sent now would be refused too. */
const WAIT_ERRORS = new Set(['busy', 'rate_limited', 'overloaded', 'unavailable']);
const GENERIC_ERROR = 'Something went wrong. Please try again.';
const TOO_LONG = 'Please keep your question under 1,000 characters.';

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Read `{"error": code}` from an API error reply, if there is one. */
async function errorCode(response: Response): Promise<string> {
  try {
    const body: unknown = await response.json();
    const code = (body as { error?: unknown })?.error;
    return typeof code === 'string' ? code : '';
  } catch {
    return '';
  }
}

function textOf(data: string): string | null {
  try {
    const parsed: unknown = JSON.parse(data);
    const text = (parsed as { text?: unknown })?.text;
    return typeof text === 'string' ? text : null;
  } catch {
    return null;
  }
}

class Answer {
  readonly root: HTMLElement;
  private readonly body: HTMLElement;
  private readonly text: Text;
  done = false;
  failed = false;

  constructor(log: HTMLElement) {
    this.root = el('div', 'msg msg--bot');
    this.root.setAttribute('aria-busy', 'true');
    this.root.append(el('p', 'msg__who', 'Assistant'));
    this.body = el('p', 'msg__text');
    this.text = document.createTextNode('');
    this.body.append(this.text);
    this.root.append(this.body);
    log.append(this.root);
  }

  get value(): string {
    return this.text.data;
  }

  append(text: string): void {
    this.text.appendData(text);
  }

  replace(text: string): void {
    this.text.data = text;
    this.root.classList.add('msg--replaced');
  }

  sources(links: { href: string; title: string }[]): void {
    if (links.length === 0) return;
    const nav = el('nav', 'msg__sources');
    nav.setAttribute('aria-label', 'Sources');
    nav.append(el('span', 'msg__sources-label', 'Sources: '));
    const list = el('ul');
    for (const link of links) {
      const item = el('li');
      const a = el('a', undefined, link.title);
      a.href = link.href;
      item.append(a);
      list.append(item);
    }
    nav.append(list);
    this.root.append(nav);
  }

  error(message: string): void {
    this.failed = true;
    this.root.append(el('p', 'msg__error', message));
  }

  end(): void {
    this.root.setAttribute('aria-busy', 'false');
  }
}

/**
 * Keeps a streaming answer in view. The log scrolls down with the text until the
 * question reaches the top, then stops, so a long answer is read from its start. If the
 * visitor scrolls away, the log is left where they put it.
 */
class Follower {
  private last: number | null = null;

  constructor(
    private readonly log: HTMLElement,
    private readonly turn: HTMLElement,
  ) {}

  update(): void {
    const bottom = Math.max(0, this.log.scrollHeight - this.log.clientHeight);
    // A shorter answer (the output guard's `replace`) moves the log up by itself: only
    // other changes are the visitor's. Browsers round scrollTop, so allow 2px.
    if (this.last !== null && Math.abs(this.log.scrollTop - Math.min(this.last, bottom)) > 2) return;
    const offset = this.turn.getBoundingClientRect().top - this.log.getBoundingClientRect().top;
    const questionAtTop = this.log.scrollTop + offset - TURN_GAP_PX;
    this.log.scrollTop = Math.max(0, Math.min(questionAtTop, bottom));
    this.last = this.log.scrollTop;
  }
}

export class ChatWidget extends HTMLElement {
  private api = '';
  private sitekey = '';
  private known: KnownPages = { projects: new Map() };

  private launcher!: HTMLButtonElement;
  private panel!: HTMLElement;
  private log!: HTMLElement;
  private status!: HTMLElement;
  private announcer!: HTMLElement;
  private check!: HTMLElement;
  private form!: HTMLFormElement;
  private input!: HTMLTextAreaElement;
  private send!: HTMLButtonElement;
  private restart!: HTMLButtonElement;
  private offline!: HTMLElement;

  private phase: Phase = 'idle';
  private session: Session | null = null;
  private turnstile: TurnstileApi | null = null;
  private widgetId: string | undefined;
  private onToken: ((token: string) => void) | null = null;
  private inflight: AbortController | null = null;
  private initialized = false;
  /** The input holds a question from the page, to ask once the chat is ready. */
  private queued = false;

  connectedCallback(): void {
    // The children may not be parsed yet when the element is connected (a parser can
    // connect it at its start tag), so wire up once the markup is complete.
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', () => this.init(), { once: true });
    } else {
      queueMicrotask(() => this.init());
    }
  }

  private init(): void {
    if (this.initialized || !this.isConnected) return;
    this.initialized = true;
    this.api = (this.dataset.api ?? '').replace(/\/+$/, '');
    this.sitekey = this.dataset.sitekey ?? '';
    this.known = parseKnownPages(this.dataset.projects);

    const ref = <T extends HTMLElement>(name: string): T => {
      const node = this.querySelector<T>(`[data-ref="${name}"]`);
      if (!node) throw new Error(`chat-widget: missing [data-ref="${name}"]`);
      return node;
    };
    this.launcher = ref('launcher');
    this.panel = ref('panel');
    this.log = ref('log');
    this.status = ref('status');
    this.announcer = ref('announce');
    this.check = ref('check');
    this.form = ref('form');
    this.input = ref('input');
    this.send = ref('send');
    this.restart = ref('restart');
    this.offline = ref('offline');

    this.launcher.addEventListener('click', () => (this.panel.hidden ? this.open() : this.close()));
    ref('close').addEventListener('click', () => this.close());
    this.panel.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') this.close();
    });
    this.form.addEventListener('submit', (e) => {
      e.preventDefault();
      void this.submit();
    });
    this.input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        void this.submit();
      }
    });
    this.restart.addEventListener('click', () => this.newConversation());
    this.log.addEventListener('click', (e) => {
      const button = e.target instanceof Element ? e.target.closest('[data-suggest]') : null;
      if (button && this.phase === 'ready') {
        this.input.value = button.textContent?.trim() ?? '';
        void this.submit();
      }
    });
    document.addEventListener('click', (e) => {
      const target = e.target instanceof Element ? e.target.closest('[data-open-chat], [data-ask]') : null;
      if (!target || !this.isConnected) return;
      e.preventDefault();
      if (target.matches('[data-ask]')) this.askFromPage(target.textContent ?? '');
      else this.open();
    });
    document.addEventListener('submit', (e) => {
      const form = e.target instanceof Element ? e.target.closest('[data-ask-form]') : null;
      if (!form || !this.isConnected) return;
      e.preventDefault();
      const field = form.querySelector('input');
      this.askFromPage(field?.value ?? '');
      if (field) field.value = '';
    });
    window.addEventListener('pagehide', () => this.inflight?.abort());
  }

  open(): void {
    this.panel.hidden = false;
    this.launcher.setAttribute('aria-expanded', 'true');
    this.classList.add('is-open');
    if (this.phase === 'idle') void this.start();
    (this.input.disabled ? this.panel : this.input).focus();
  }

  /** Open the panel and ask this question as soon as the chat is ready. */
  private askFromPage(text: string): void {
    const question = text.trim().slice(0, MAX_QUESTION);
    if (question !== '') {
      this.input.value = question;
      this.queued = true;
    }
    this.open();
    this.askQueued();
  }

  private askQueued(): void {
    if (this.queued && this.phase === 'ready') void this.submit();
  }

  close(): void {
    this.panel.hidden = true;
    this.launcher.setAttribute('aria-expanded', 'false');
    this.classList.remove('is-open');
    this.launcher.focus();
  }

  private setPhase(phase: Phase, status = ''): void {
    this.phase = phase;
    this.status.textContent = status;
    const canType = phase === 'ready';
    this.input.disabled = !canType;
    this.send.disabled = !canType;
    this.restart.hidden = phase !== 'limit';
    for (const button of this.log.querySelectorAll<HTMLButtonElement>('[data-suggest]')) {
      button.disabled = !canType;
    }
    this.offline.hidden = phase !== 'offline';
    this.form.hidden = phase === 'offline';
    this.dataset.phase = phase;
  }

  private async start(): Promise<void> {
    this.setPhase('checking', 'Checking whether the assistant is online…');
    if (!(await this.healthy())) {
      this.goOffline();
    } else if (await this.verify()) {
      this.askQueued();
    }
  }

  private async healthy(): Promise<boolean> {
    try {
      const response = await fetch(`${this.api}/healthz`, {
        credentials: 'omit',
        cache: 'no-store',
        signal: AbortSignal.timeout(HEALTH_TIMEOUT_MS),
      });
      if (!response.ok) return false;
      const body = (await response.json()) as { ok?: unknown; model_ready?: unknown };
      return body.ok === true && body.model_ready === true;
    } catch {
      return false;
    }
  }

  private goOffline(): void {
    this.session = null;
    this.setPhase('offline');
    this.offline.focus();
  }

  /** Run Turnstile and exchange its token for a session. Resolves once a session exists. */
  private async verify(): Promise<boolean> {
    this.session = null;
    this.setPhase('verifying', 'Checking that you are human…');
    let token: string;
    try {
      token = await this.turnstileToken();
    } catch (error) {
      this.setPhase('idle', `${(error as Error).message}. Close and reopen the chat to retry.`);
      return false;
    }
    this.setPhase('verifying', 'Starting a conversation…');
    let response: Response;
    try {
      response = await fetch(`${this.api}/v1/session`, {
        method: 'POST',
        credentials: 'omit',
        cache: 'no-store',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ turnstile: token }),
      });
    } catch {
      this.goOffline();
      return false;
    }
    if (!response.ok) {
      const code = await errorCode(response);
      if (response.status === 403) {
        this.setPhase('idle', 'The human check failed. Reload the page and try again.');
      } else {
        this.setPhase('idle', `${ERROR_TEXT[code] ?? GENERIC_ERROR} Close and reopen the chat to retry.`);
      }
      return false;
    }
    try {
      const body = (await response.json()) as {
        token?: unknown;
        expires_in?: unknown;
        max_messages?: unknown;
      };
      if (
        typeof body.token !== 'string' ||
        typeof body.expires_in !== 'number' ||
        typeof body.max_messages !== 'number'
      ) {
        throw new Error('bad session reply');
      }
      this.session = {
        token: body.token,
        expiresAt: Date.now() + body.expires_in * 1000 - SESSION_MARGIN_MS,
        left: body.max_messages,
      };
    } catch {
      this.setPhase('idle', GENERIC_ERROR);
      return false;
    }
    this.setPhase('ready');
    if (!this.panel.hidden) this.input.focus();
    return true;
  }

  private async turnstileToken(): Promise<string> {
    this.turnstile ??= await loadTurnstile();
    const turnstile = this.turnstile;
    return new Promise<string>((resolve, reject) => {
      this.onToken = resolve;
      const fail = (message: string) => {
        this.onToken = null;
        reject(new Error(message));
      };
      if (this.widgetId === undefined) {
        this.widgetId = turnstile.render(this.check, {
          sitekey: this.sitekey,
          action: 'chat-session',
          theme: 'auto',
          size: 'flexible',
          appearance: 'interaction-only',
          callback: (token) => this.onToken?.(token),
          'error-callback': () => {
            fail('The human check could not finish');
            return true;
          },
          'expired-callback': () => turnstile.reset(this.widgetId),
          'timeout-callback': () => fail('The human check timed out'),
        });
      } else {
        turnstile.reset(this.widgetId);
      }
    }).finally(() => {
      this.onToken = null;
    });
  }

  private async newConversation(): Promise<void> {
    for (const message of this.log.querySelectorAll('.msg')) message.remove();
    if (await this.verify()) this.askQueued();
  }

  private async submit(): Promise<void> {
    const question = this.input.value.trim();
    if (this.phase !== 'ready' || question === '' || !this.session) return;
    this.queued = false;
    if (question.length > MAX_QUESTION) {
      this.status.textContent = TOO_LONG;
      return;
    }
    if (Date.now() >= this.session.expiresAt && !(await this.verify())) return;
    // A question asked from the page during the renewal is waiting in the input.
    if (!this.queued) this.input.value = '';
    await this.ask(question, true);
  }

  private async ask(question: string, mayRenew: boolean): Promise<void> {
    const session = this.session;
    if (!session) return;
    this.setPhase('busy', 'Answering…');
    const turn = el('div', 'msg msg--you');
    turn.append(el('p', 'msg__who', 'You'), el('p', 'msg__text', question));
    this.log.append(turn);
    const answer = new Answer(this.log);
    const follower = new Follower(this.log, turn);
    follower.update();

    this.inflight = new AbortController();
    let response: Response;
    try {
      response = await fetch(`${this.api}/v1/chat`, {
        method: 'POST',
        credentials: 'omit',
        cache: 'no-store',
        headers: {
          'content-type': 'application/json',
          authorization: `Bearer ${session.token}`,
        },
        body: JSON.stringify({ message: question }),
        signal: this.inflight.signal,
      });
    } catch {
      answer.error('The assistant could not be reached.');
      answer.end();
      follower.update();
      this.inflight = null;
      if (await this.healthy()) {
        this.setPhase('ready');
        this.askQueued();
      } else {
        this.goOffline();
      }
      return;
    }

    if (!response.ok) {
      const code = await errorCode(response);
      this.inflight = null;
      if (response.status === 401 && mayRenew) {
        // The session expired or the API restarted: start a new one and ask again once.
        turn.remove();
        answer.root.remove();
        if (await this.verify()) await this.ask(question, false);
        return;
      }
      answer.end();
      if (code === 'conversation_limit') {
        answer.error('This conversation has reached its question limit.');
        follower.update();
        this.setPhase('limit', 'Start a new conversation to keep asking.');
        return;
      }
      answer.error(ERROR_TEXT[code] ?? GENERIC_ERROR);
      follower.update();
      this.setPhase('ready');
      // When told to wait, leave the question in the input for the visitor to send.
      if (WAIT_ERRORS.has(code)) this.queued = false;
      this.askQueued();
      return;
    }

    session.left -= 1;
    try {
      if (!response.body) throw new Error('no body');
      await readSse(response.body, (event) => {
        this.onEvent(event, answer);
        follower.update();
      });
    } catch {
      // Network failure, idle timeout or abort: handled below as an unfinished answer.
    } finally {
      this.inflight = null;
    }
    if (!answer.done && !answer.failed) {
      answer.error('The answer was cut off. Please try again.');
    }
    answer.end();
    follower.update();
    if (answer.done) this.announcer.textContent = `Assistant: ${answer.value}`;
    if (session.left <= 0) {
      this.setPhase('limit', 'This conversation has reached its question limit.');
    } else {
      this.setPhase('ready', session.left <= 3 ? `${session.left} questions left in this conversation.` : '');
      if (!this.panel.hidden) this.input.focus();
      this.askQueued();
    }
  }

  private onEvent(event: SseEvent, answer: Answer): void {
    if (answer.done || answer.failed) return;
    switch (event.event) {
      case 'delta': {
        const text = textOf(event.data);
        if (text !== null) answer.append(text);
        break;
      }
      case 'replace': {
        const text = textOf(event.data);
        if (text !== null) answer.replace(text);
        break;
      }
      case 'sources': {
        let payload: unknown = null;
        try {
          payload = JSON.parse(event.data);
        } catch {
          // A malformed list shows no links.
        }
        answer.sources(sourceLinks(payload, this.known));
        break;
      }
      case 'done':
        answer.done = true;
        break;
      case 'error': {
        let message = 'The answer stopped early. Please try again.';
        try {
          const parsed = JSON.parse(event.data) as { message?: unknown };
          if (typeof parsed.message === 'string' && parsed.message.length <= 200) {
            message = parsed.message;
          }
        } catch {
          // Keep the generic message.
        }
        answer.error(message);
        break;
      }
      default:
        // Unknown events are ignored.
        break;
    }
  }
}

if (!customElements.get('chat-widget')) {
  customElements.define('chat-widget', ChatWidget);
}
