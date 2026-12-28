// @vitest-environment happy-dom
/**
 * The chat widget against a fake API: streaming, the output guard's `replace`, errors,
 * session renewal, the offline FAQ, and (AGENTS.md rule 5) hostile text and links.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import '../../src/scripts/chat/widget.ts';
import type { TurnstileApi } from '../../src/scripts/chat/turnstile.ts';

const API = 'http://127.0.0.1:8080';
const PROJECTS = [
  { slug: 'gridcast', title: 'GridCast-AU' },
  { slug: 'minime', title: 'MiniMe' },
];

/** The same data-ref structure ChatWidget.astro renders (tests/dist checks the build). */
function mount(): HTMLElement {
  document.body.innerHTML = `
    <button type="button" data-open-chat id="cta">Ask</button>
    <form data-ask-form>
      <input type="text"><button type="submit">Ask</button>
      <button type="button" data-ask> Why should we hire him? </button>
    </form>
    <chat-widget data-api="${API}" data-sitekey="1x00000000000000000000AA"
                 data-projects='${JSON.stringify(PROJECTS)}'>
      <button type="button" data-ref="launcher" aria-expanded="false">Ask about Nam</button>
      <section data-ref="panel" tabindex="-1" hidden>
        <button type="button" data-ref="close">×</button>
        <div data-ref="log"><button type="button" data-suggest disabled> What is GridCast-AU? </button></div>
        <p data-ref="status"></p>
        <p data-ref="announce"></p>
        <div data-ref="check"></div>
        <button type="button" data-ref="restart" hidden>New</button>
        <form data-ref="form">
          <textarea data-ref="input" disabled></textarea>
          <button type="submit" data-ref="send" disabled>Send</button>
        </form>
        <section data-ref="offline" tabindex="-1" hidden><p>FAQ here</p></section>
      </section>
    </chat-widget>`;
  return document.querySelector('chat-widget') as HTMLElement;
}

const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector(sel) as T;

function sse(...events: [string, unknown][]): string {
  return events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join('');
}

function streamResponse(...chunks: string[]): Response {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  });
  return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } });
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

interface Call {
  url: string;
  init: RequestInit;
}

/** A fake API: `chat` answers each POST /v1/chat in turn. */
function fakeApi(options: {
  healthy?: boolean | 'down';
  session?: () => Response;
  chat?: (() => Response)[];
}) {
  const calls: Call[] = [];
  const chats = [...(options.chat ?? [])];
  let sessions = 0;
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
    const url = String(input);
    calls.push({ url, init });
    if (url === `${API}/healthz`) {
      if (options.healthy === 'down') throw new TypeError('Failed to fetch');
      return json(200, { ok: true, model_ready: options.healthy ?? true });
    }
    if (url === `${API}/v1/session`) {
      sessions += 1;
      return options.session ? options.session() : json(200, { token: `tok-${sessions}`, expires_in: 1800, max_messages: 20 });
    }
    if (url === `${API}/v1/chat`) {
      const next = chats.shift();
      if (!next) throw new Error('unexpected chat call');
      return next();
    }
    throw new Error(`unexpected fetch ${url}`);
  });
  vi.stubGlobal('fetch', fetchMock);
  return { calls, sessions: () => sessions };
}

function fakeTurnstile(): TurnstileApi & { renders: number; resets: number } {
  let callback: ((token: string) => void) | undefined;
  const api = {
    renders: 0,
    resets: 0,
    render(_el: HTMLElement, options: { callback?: (token: string) => void }) {
      api.renders += 1;
      callback = options.callback;
      queueMicrotask(() => callback?.('XXXX.DUMMY.TOKEN.XXXX'));
      return 'widget-1';
    },
    reset() {
      api.resets += 1;
      queueMicrotask(() => callback?.('XXXX.DUMMY.TOKEN.XXXX'));
    },
    remove() {},
  };
  window.turnstile = api;
  return api;
}

async function openReady() {
  q('[data-ref="launcher"]').click();
  await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('ready'));
}

async function ask(text: string) {
  const input = q<HTMLTextAreaElement>('[data-ref="input"]');
  input.value = text;
  q<HTMLFormElement>('[data-ref="form"]').dispatchEvent(new Event('submit', { cancelable: true }));
  await vi.waitFor(() => expect(['ready', 'limit']).toContain(q('chat-widget').dataset.phase));
}

/** A chat reply whose events the test sends one at a time. */
function liveResponse() {
  const encoder = new TextEncoder();
  let controller!: ReadableStreamDefaultController<Uint8Array>;
  const body = new ReadableStream<Uint8Array>({ start: (c) => void (controller = c) });
  return {
    response: new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }),
    push: (...events: [string, unknown][]) => controller.enqueue(encoder.encode(sse(...events))),
    close: () => controller.close(),
  };
}

/**
 * happy-dom has no layout, so give the log one: 300px high, with the question 400px down
 * and an answer that grows by 1px per character. Like a browser, scrollTop is clamped.
 */
function fakeLayout(): HTMLElement {
  const log = q('[data-ref="log"]');
  let top = 0;
  const height = () => 500 + (lastAnswer()?.querySelector('.msg__text')?.textContent?.length ?? 0);
  const clamp = (y: number) => Math.min(Math.max(0, y), height() - 300);
  Object.defineProperties(log, {
    clientHeight: { get: () => 300 },
    scrollHeight: { get: height },
    scrollTop: { get: () => (top = clamp(top)), set: (y: number) => void (top = clamp(y)) },
  });
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    if (this === log) return new DOMRect(0, 0, 400, 300);
    if (this.classList.contains('msg--you')) return new DOMRect(0, 400 - log.scrollTop, 400, 50);
    return rect.call(this);
  });
  return log;
}

const answers = () => [...document.querySelectorAll('.msg--bot')] as HTMLElement[];
const lastAnswer = () => answers().at(-1) as HTMLElement;

beforeEach(async () => {
  mount();
  await new Promise((resolve) => setTimeout(resolve, 0));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  delete window.turnstile;
  document.body.innerHTML = '';
});

describe('chat widget', () => {
  it('shows the offline FAQ when the API is down, without loading Turnstile', async () => {
    fakeApi({ healthy: 'down' });
    q('[data-ref="launcher"]').click();
    await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('offline'));
    expect(q('[data-ref="offline"]').hidden).toBe(false);
    expect(q('[data-ref="form"]').hidden).toBe(true);
    expect(document.querySelector('script')).toBeNull();
  });

  it('shows the offline FAQ when the model is not loaded', async () => {
    fakeApi({ healthy: false });
    q('[data-ref="launcher"]').click();
    await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('offline'));
  });

  it('opens from any [data-open-chat] button', async () => {
    fakeApi({ healthy: 'down' });
    q('#cta').click();
    expect(q('[data-ref="panel"]').hidden).toBe(false);
    expect(q('[data-ref="launcher"]').getAttribute('aria-expanded')).toBe('true');
    await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('offline'));
  });

  it('streams an answer and sends only the question, without cookies', async () => {
    const turnstile = fakeTurnstile();
    const api = fakeApi({
      chat: [
        () =>
          streamResponse(
            sse(['delta', { text: 'Nam built ' }]),
            ': keep-alive\n\n',
            sse(['delta', { text: 'GridCast-AU.' }], ['sources', { sources: [{ title: 'x', url: '/projects/gridcast' }] }], ['done', {}]),
          ),
      ],
    });
    await openReady();
    expect(turnstile.renders).toBe(1);

    const session = api.calls.find((c) => c.url.endsWith('/v1/session'));
    expect(JSON.parse(String(session?.init.body))).toEqual({ turnstile: 'XXXX.DUMMY.TOKEN.XXXX' });

    await ask('  What did Nam build?  ');
    const chat = api.calls.find((c) => c.url.endsWith('/v1/chat'));
    expect(chat?.init.credentials).toBe('omit');
    expect(chat?.init.method).toBe('POST');
    expect(JSON.parse(String(chat?.init.body))).toEqual({ message: 'What did Nam build?' });
    expect((chat?.init.headers as Record<string, string>).authorization).toBe('Bearer tok-1');
    for (const call of api.calls) expect(call.init.credentials).toBe('omit');

    const answer = lastAnswer();
    expect(answer.querySelector('.msg__text')?.textContent).toBe('Nam built GridCast-AU.');
    expect(answer.getAttribute('aria-busy')).toBe('false');
    const link = answer.querySelector('a');
    expect(link?.getAttribute('href')).toBe('/projects/gridcast/');
    expect(link?.textContent).toBe('GridCast-AU');
    expect(q('[data-ref="announce"]').textContent).toBe('Assistant: Nam built GridCast-AU.');
    expect(q<HTMLTextAreaElement>('[data-ref="input"]').disabled).toBe(false);
  });

  it('shows hostile text as text and drops hostile links', async () => {
    fakeTurnstile();
    const hostile =
      '<img src=x onerror="window.pwned=1"><script>window.pwned=1</script>' +
      '<a href="javascript:alert(1)">click</a>[link](javascript:alert(1)) &lt;b&gt;';
    fakeApi({
      chat: [
        () =>
          streamResponse(
            sse(
              ['delta', { text: hostile }],
              [
                'sources',
                {
                  sources: [
                    { title: '<b>x</b>', url: 'javascript:alert(1)' },
                    { title: 'evil', url: 'https://evil.example/' },
                    { title: 'evil', url: '//evil.example/projects/gridcast' },
                    { title: 'unknown', url: '/projects/not-a-project' },
                    { title: '<img src=x onerror=alert(1)>', url: '/projects/minime' },
                  ],
                },
              ],
              ['done', {}],
            ),
          ),
      ],
    });
    await openReady();
    await ask('hi');

    const answer = lastAnswer();
    expect(answer.querySelector('.msg__text')?.textContent).toBe(hostile);
    expect(answer.querySelectorAll('img, script, b, iframe').length).toBe(0);
    expect(document.querySelectorAll('[onerror]').length).toBe(0);
    const links = [...answer.querySelectorAll('a')];
    expect(links.map((a) => [a.getAttribute('href'), a.textContent])).toEqual([['/projects/minime/', 'MiniMe']]);
    expect((window as unknown as { pwned?: number }).pwned).toBeUndefined();
  });

  it('replaces the streamed text when the output guard stops an answer', async () => {
    fakeTurnstile();
    fakeApi({
      chat: [
        () =>
          streamResponse(
            sse(['delta', { text: 'Something the guard caught' }], ['replace', { text: 'Sorry, I can’t share that.' }], ['sources', { sources: [] }], ['done', {}]),
          ),
      ],
    });
    await openReady();
    await ask('hi');
    const answer = lastAnswer();
    expect(answer.querySelector('.msg__text')?.textContent).toBe('Sorry, I can’t share that.');
    expect(answer.classList.contains('msg--replaced')).toBe(true);
    expect(answer.querySelector('a')).toBeNull();
  });

  it('shows an error event and keeps the conversation usable', async () => {
    fakeTurnstile();
    fakeApi({
      chat: [() => streamResponse(sse(['delta', { text: 'Partial' }], ['error', { message: 'The answer took too long. Please try a shorter question.' }]))],
    });
    await openReady();
    await ask('hi');
    expect(lastAnswer().querySelector('.msg__error')?.textContent).toBe(
      'The answer took too long. Please try a shorter question.',
    );
    expect(q('chat-widget').dataset.phase).toBe('ready');
  });

  it('scrolls with the answer until the question reaches the top', async () => {
    fakeTurnstile();
    const live = liveResponse();
    fakeApi({ chat: [() => live.response] });
    await openReady();
    const log = fakeLayout();
    const done = ask('hi');
    await vi.waitFor(() => expect(log.scrollTop).toBe(200)); // the end of the empty answer
    live.push(['delta', { text: 'a'.repeat(100) }]);
    await vi.waitFor(() => expect(log.scrollTop).toBe(300)); // still at the end
    live.push(['delta', { text: 'b'.repeat(1000) }]);
    await vi.waitFor(() => expect(log.scrollTop).toBe(388)); // the question, 12px from the top
    live.push(['delta', { text: 'c'.repeat(1000) }], ['sources', { sources: [] }], ['done', {}]);
    live.close();
    await done;
    expect(lastAnswer().querySelector('.msg__text')?.textContent).toHaveLength(2100);
    expect(log.scrollTop).toBe(388);
  });

  it('stops following the answer once the visitor scrolls', async () => {
    fakeTurnstile();
    const live = liveResponse();
    fakeApi({ chat: [() => live.response] });
    await openReady();
    const log = fakeLayout();
    const done = ask('hi');
    live.push(['delta', { text: 'a'.repeat(100) }]);
    await vi.waitFor(() => expect(log.scrollTop).toBe(300));
    log.scrollTop = 40;
    live.push(['delta', { text: 'b'.repeat(1000) }], ['sources', { sources: [] }], ['done', {}]);
    live.close();
    await done;
    expect(log.scrollTop).toBe(40);
  });

  it('keeps following when the output guard replaces the text with a shorter one', async () => {
    fakeTurnstile();
    const live = liveResponse();
    fakeApi({ chat: [() => live.response] });
    await openReady();
    const log = fakeLayout();
    const done = ask('hi');
    live.push(['delta', { text: 'a'.repeat(150) }]);
    await vi.waitFor(() => expect(log.scrollTop).toBe(350));
    live.push(['replace', { text: 'b'.repeat(20) }]);
    await vi.waitFor(() => expect(log.scrollTop).toBe(220));
    live.push(['delta', { text: 'c'.repeat(100) }], ['sources', { sources: [] }], ['done', {}]);
    live.close();
    await done;
    expect(log.scrollTop).toBe(320);
  });

  it('says when an answer is cut off without a done event', async () => {
    fakeTurnstile();
    fakeApi({ chat: [() => streamResponse(sse(['delta', { text: 'Half an ans' }]))] });
    await openReady();
    await ask('hi');
    expect(lastAnswer().querySelector('.msg__error')?.textContent).toMatch(/cut off/);
  });

  it('renews an expired session once and asks again', async () => {
    const turnstile = fakeTurnstile();
    const api = fakeApi({
      chat: [
        () => json(401, { error: 'unauthorized', message: 'start a session first' }),
        () => streamResponse(sse(['delta', { text: 'Fresh answer' }], ['sources', { sources: [] }], ['done', {}])),
      ],
    });
    await openReady();
    await ask('hi');
    expect(api.sessions()).toBe(2);
    expect(turnstile.resets).toBe(1);
    expect(answers()).toHaveLength(1);
    expect(lastAnswer().querySelector('.msg__text')?.textContent).toBe('Fresh answer');
    const chats = api.calls.filter((c) => c.url.endsWith('/v1/chat'));
    expect((chats[1]?.init.headers as Record<string, string>).authorization).toBe('Bearer tok-2');
  });

  it('does not loop when a renewed session is refused too', async () => {
    fakeTurnstile();
    const api = fakeApi({
      chat: [
        () => json(401, { error: 'unauthorized' }),
        () => json(401, { error: 'unauthorized' }),
      ],
    });
    await openReady();
    await ask('hi');
    expect(api.calls.filter((c) => c.url.endsWith('/v1/chat'))).toHaveLength(2);
    expect(lastAnswer().querySelector('.msg__error')).not.toBeNull();
  });

  it('offers a new conversation at the question limit', async () => {
    fakeTurnstile();
    fakeApi({ chat: [() => json(429, { error: 'conversation_limit', message: '...' })] });
    await openReady();
    await ask('hi');
    expect(q('chat-widget').dataset.phase).toBe('limit');
    const restart = q('[data-ref="restart"]');
    expect(restart.hidden).toBe(false);
    restart.click();
    await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('ready'));
    expect(answers()).toHaveLength(0);
    expect(q('[data-suggest]')).not.toBeNull();
  });

  it('uses its own wording for API errors, not the server’s', async () => {
    fakeTurnstile();
    fakeApi({ chat: [() => json(503, { error: 'overloaded', message: '<b>server text</b>' })] });
    await openReady();
    await ask('hi');
    expect(lastAnswer().querySelector('.msg__error')?.textContent).toBe(
      'The assistant is busy right now. Please try again in a minute.',
    );
  });

  it('reports a failed human check without opening the chat', async () => {
    fakeTurnstile();
    fakeApi({ session: () => json(403, { error: 'forbidden' }) });
    q('[data-ref="launcher"]').click();
    await vi.waitFor(() => expect(q('[data-ref="status"]').textContent).toMatch(/human check failed/));
    expect(q<HTMLTextAreaElement>('[data-ref="input"]').disabled).toBe(true);
  });

  it('asks a suggested question in one click, only when ready', async () => {
    fakeTurnstile();
    const api = fakeApi({
      chat: [() => streamResponse(sse(['delta', { text: 'A forecasting system.' }], ['sources', { sources: [] }], ['done', {}]))],
    });
    const suggestion = q<HTMLButtonElement>('[data-suggest]');
    expect(suggestion.disabled).toBe(true);
    await openReady();
    expect(suggestion.disabled).toBe(false);
    suggestion.click();
    await vi.waitFor(() => expect(lastAnswer()?.getAttribute('aria-busy')).toBe('false'));
    const chat = api.calls.find((c) => c.url.endsWith('/v1/chat'));
    expect(JSON.parse(String(chat?.init.body))).toEqual({ message: 'What is GridCast-AU?' });
  });

  describe('questions asked from the page', () => {
    const reply = (text: string) => () =>
      streamResponse(sse(['delta', { text }], ['sources', { sources: [] }], ['done', {}]));
    const asked = (api: { calls: Call[] }) =>
      api.calls.filter((c) => c.url.endsWith('/v1/chat')).map((c) => JSON.parse(String(c.init.body)));
    const askFromPage = (text: string) => {
      const field = q<HTMLInputElement>('[data-ask-form] input');
      field.value = text;
      const event = new Event('submit', { bubbles: true, cancelable: true });
      q('[data-ask-form]').dispatchEvent(event);
      return { field, event };
    };

    it('sends nothing until asked, then opens, runs the checks and asks once', async () => {
      const turnstile = fakeTurnstile();
      const api = fakeApi({ chat: [reply('Because.')] });
      await new Promise((r) => setTimeout(r, 10));
      expect(api.calls).toHaveLength(0);
      expect(turnstile.renders).toBe(0);

      const { field, event } = askFromPage('  What did he build?  ');
      expect(event.defaultPrevented).toBe(true);
      expect(field.value).toBe('');
      expect(q('[data-ref="panel"]').hidden).toBe(false);
      // The visitor sees the question while the checks run.
      expect(q<HTMLTextAreaElement>('[data-ref="input"]').value).toBe('What did he build?');

      await vi.waitFor(() => expect(lastAnswer()?.getAttribute('aria-busy')).toBe('false'));
      expect(api.calls.map((c) => new URL(c.url).pathname)).toEqual(['/healthz', '/v1/session', '/v1/chat']);
      expect(asked(api)).toEqual([{ message: 'What did he build?' }]);
      expect(q<HTMLTextAreaElement>('[data-ref="input"]').value).toBe('');
    });

    it('asks a suggested question, straight away when the chat is ready', async () => {
      fakeTurnstile();
      const api = fakeApi({ chat: [reply('Because.')] });
      await openReady();
      q('[data-ask]').click();
      await vi.waitFor(() => expect(lastAnswer()?.getAttribute('aria-busy')).toBe('false'));
      expect(asked(api)).toEqual([{ message: 'Why should we hire him?' }]);
      expect(api.sessions()).toBe(1);
    });

    it('waits for the current answer to finish', async () => {
      fakeTurnstile();
      const live = liveResponse();
      const api = fakeApi({ chat: [() => live.response, reply('Second.')] });
      await openReady();
      q('[data-ask]').click();
      await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('busy'));
      askFromPage('And then?');
      await new Promise((r) => setTimeout(r, 10));
      expect(asked(api)).toHaveLength(1);
      live.push(['delta', { text: 'First.' }], ['done', {}]);
      live.close();
      await vi.waitFor(() => expect(answers()).toHaveLength(2));
      await vi.waitFor(() => expect(lastAnswer().getAttribute('aria-busy')).toBe('false'));
      expect(asked(api)).toEqual([{ message: 'Why should we hire him?' }, { message: 'And then?' }]);
    });

    /** Ask one question, ask a second from the page while it is running, then fail the first. */
    const failFirst = async (first: () => Response, ...rest: (() => Response)[]) => {
      fakeTurnstile();
      let fail!: () => void;
      const failed = new Promise<void>((resolve) => (fail = resolve));
      const api = fakeApi({ chat: [() => failed.then(first) as unknown as Response, ...rest] });
      await openReady();
      q('[data-ask]').click();
      await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('busy'));
      askFromPage('And then?');
      fail();
      return api;
    };
    const dropped = () => {
      throw new TypeError('Failed to fetch');
    };

    it.each([
      ['an API error', () => json(500, { error: 'internal' })],
      ['a dropped connection', dropped],
    ])('still asks the waiting question after %s', async (_name, first) => {
      const api = await failFirst(first, reply('Second.'));
      await vi.waitFor(() => expect(answers()).toHaveLength(2));
      await vi.waitFor(() => expect(lastAnswer().getAttribute('aria-busy')).toBe('false'));
      expect(asked(api)).toEqual([{ message: 'Why should we hire him?' }, { message: 'And then?' }]);
      expect(q<HTMLTextAreaElement>('[data-ref="input"]').value).toBe('');
    });

    it.each([
      [409, 'busy'],
      [429, 'rate_limited'],
      [503, 'overloaded'],
      [503, 'unavailable'],
    ])('keeps the waiting question for the visitor to send when told to wait (%i %s)', async (status, error) => {
      const api = await failFirst(() => json(status, { error }));
      await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('ready'));
      const input = q<HTMLTextAreaElement>('[data-ref="input"]');
      expect(input.value).toBe('And then?');
      // It is an ordinary draft now, so opening the chat from the page must not send it.
      askFromPage('');
      await new Promise((r) => setTimeout(r, 10));
      expect(asked(api)).toEqual([{ message: 'Why should we hire him?' }]);
      expect(input.value).toBe('And then?');
    });

    it('asks both questions when the second arrives while an expired session is renewed', async () => {
      const turnstile = fakeTurnstile();
      const api = fakeApi({
        session: () => json(200, { token: 'tok', expires_in: 0, max_messages: 20 }),
        chat: [reply('First.'), reply('Second.')],
      });
      await openReady();
      askFromPage('One?');
      expect(turnstile.resets).toBe(1);
      askFromPage('Two?');
      await vi.waitFor(() => expect(answers()).toHaveLength(2));
      await vi.waitFor(() => expect(lastAnswer().getAttribute('aria-busy')).toBe('false'));
      expect(asked(api)).toEqual([{ message: 'One?' }, { message: 'Two?' }]);
    });

    it('shows the FAQ instead when the assistant is offline', async () => {
      const api = fakeApi({ healthy: 'down' });
      askFromPage('Hello?');
      await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('offline'));
      expect(q('[data-ref="offline"]').hidden).toBe(false);
      expect(asked(api)).toHaveLength(0);
    });

    it('keeps the question for the new conversation at the question limit', async () => {
      fakeTurnstile();
      const api = fakeApi({ chat: [() => json(429, { error: 'conversation_limit' }), reply('Fresh.')] });
      await openReady();
      await ask('hi');
      askFromPage('One more?');
      await new Promise((r) => setTimeout(r, 10));
      expect(asked(api)).toHaveLength(1);
      q('[data-ref="restart"]').click();
      await vi.waitFor(() => expect(lastAnswer()?.getAttribute('aria-busy')).toBe('false'));
      expect(asked(api)).toEqual([{ message: 'hi' }, { message: 'One more?' }]);
      expect(api.sessions()).toBe(2);
    });

    it('never sends a draft the visitor has not sent', async () => {
      fakeTurnstile();
      const api = fakeApi({ chat: [reply('Because.')] });
      askFromPage('Why?');
      await vi.waitFor(() => expect(lastAnswer()?.getAttribute('aria-busy')).toBe('false'));
      await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('ready'));
      q<HTMLTextAreaElement>('[data-ref="input"]').value = 'half a thou';
      askFromPage('');
      await new Promise((r) => setTimeout(r, 10));
      expect(asked(api)).toEqual([{ message: 'Why?' }]);
      expect(q<HTMLTextAreaElement>('[data-ref="input"]').value).toBe('half a thou');
    });

    it('only opens the chat for an empty question, and cuts an overlong one', async () => {
      fakeTurnstile();
      const api = fakeApi({ chat: [reply('Ok.')] });
      askFromPage('   ');
      await vi.waitFor(() => expect(q('chat-widget').dataset.phase).toBe('ready'));
      expect(asked(api)).toHaveLength(0);
      askFromPage('x'.repeat(1500));
      await vi.waitFor(() => expect(lastAnswer()?.getAttribute('aria-busy')).toBe('false'));
      expect(asked(api)).toEqual([{ message: 'x'.repeat(1000) }]);
    });
  });

  it('ignores empty questions and refuses overlong ones', async () => {
    fakeTurnstile();
    const api = fakeApi({});
    await openReady();
    const input = q<HTMLTextAreaElement>('[data-ref="input"]');
    input.value = '   ';
    q<HTMLFormElement>('[data-ref="form"]').dispatchEvent(new Event('submit', { cancelable: true }));
    input.value = 'x'.repeat(1001);
    q<HTMLFormElement>('[data-ref="form"]').dispatchEvent(new Event('submit', { cancelable: true }));
    await new Promise((r) => setTimeout(r, 10));
    expect(api.calls.filter((c) => c.url.endsWith('/v1/chat'))).toHaveLength(0);
    expect(q('[data-ref="status"]').textContent).toMatch(/1,000/);
  });

  it('closes with Escape and returns focus to the launcher', async () => {
    fakeApi({ healthy: 'down' });
    q('[data-ref="launcher"]').click();
    q('[data-ref="panel"]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(q('[data-ref="panel"]').hidden).toBe(true);
    expect(document.activeElement).toBe(q('[data-ref="launcher"]'));
  });
});
