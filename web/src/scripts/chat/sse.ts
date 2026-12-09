/**
 * A Server-Sent Events parser for `fetch` streams (EventSource can't send a POST body or
 * an Authorization header). Follows the WHATWG event-stream rules that the API's events
 * use: `event:` and `data:` fields, `:` comments (keep-alives), any line ending, and a
 * blank line to dispatch.
 */

export interface SseEvent {
  event: string;
  data: string;
}

export class SseParser {
  private buffer = '';
  private eventName = '';
  private data: string[] = [];
  private pendingCR = false;

  /** Feed decoded text; returns the events completed by it. */
  push(text: string): SseEvent[] {
    // An empty chunk must not forget a pending "\r".
    if (text === '') return [];
    let chunk = text;
    // A "\r\n" split across chunks: the "\r" already ended the line.
    if (this.pendingCR && chunk.startsWith('\n')) chunk = chunk.slice(1);
    this.pendingCR = chunk.endsWith('\r');
    this.buffer += chunk;

    const out: SseEvent[] = [];
    const lineEnd = /\r\n|\r|\n/g;
    let start = 0;
    for (let m = lineEnd.exec(this.buffer); m; m = lineEnd.exec(this.buffer)) {
      const line = this.buffer.slice(start, m.index);
      start = m.index + m[0].length;
      const event = this.line(line);
      if (event) out.push(event);
    }
    this.buffer = this.buffer.slice(start);
    return out;
  }

  private line(line: string): SseEvent | null {
    if (line === '') {
      if (this.data.length === 0) {
        this.eventName = '';
        return null;
      }
      const event = { event: this.eventName || 'message', data: this.data.join('\n') };
      this.eventName = '';
      this.data = [];
      return event;
    }
    if (line.startsWith(':')) return null;
    const colon = line.indexOf(':');
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? '' : line.slice(colon + 1);
    if (value.startsWith(' ')) value = value.slice(1);
    if (field === 'event') this.eventName = value;
    else if (field === 'data') this.data.push(value);
    // `id` and `retry` don't apply to a one-shot POST stream; unknown fields are ignored.
    return null;
  }
}

/**
 * Read a response body as SSE, calling `onEvent` for each event. Rejects if no bytes
 * arrive for `idleMs` (the API sends a keep-alive comment every 15 s while it works).
 */
export async function readSse(
  body: ReadableStream<Uint8Array>,
  onEvent: (event: SseEvent) => void,
  idleMs = 45_000,
): Promise<void> {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  const parser = new SseParser();
  try {
    for (;;) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const idle = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error('the stream went quiet')), idleMs);
      });
      const result = await Promise.race([reader.read(), idle]).finally(() =>
        clearTimeout(timer),
      );
      if (result.done) {
        // As the spec says, an event without its closing blank line is discarded: a
        // stream cut off mid-event fails closed (the widget sees no `done`).
        for (const event of parser.push(decoder.decode())) onEvent(event);
        return;
      }
      for (const event of parser.push(decoder.decode(result.value, { stream: true }))) {
        onEvent(event);
      }
    }
  } finally {
    reader.cancel().catch(() => {});
  }
}
