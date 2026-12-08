import { describe, expect, it, vi } from 'vitest';

import { readSse, SseParser, type SseEvent } from '../../src/scripts/chat/sse.ts';

const STREAM =
  ': keep-alive\n\n' +
  'event: delta\ndata: {"text":"Hello"}\n\n' +
  'event: delta\r\ndata: {"text":" world"}\r\n\r\n' +
  'event: sources\rdata: {"sources":[]}\r\r' +
  'data: line one\ndata: line two\n\n' +
  'event: done\ndata:{}\n\n';

const EXPECTED: SseEvent[] = [
  { event: 'delta', data: '{"text":"Hello"}' },
  { event: 'delta', data: '{"text":" world"}' },
  { event: 'sources', data: '{"sources":[]}' },
  { event: 'message', data: 'line one\nline two' },
  { event: 'done', data: '{}' },
];

function bodyOf(...chunks: string[]): ReadableStream<Uint8Array> {
  const encoder = new TextEncoder();
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  });
}

describe('SseParser', () => {
  it('parses events with any line ending, comments and multi-line data', () => {
    expect(new SseParser().push(STREAM)).toEqual(EXPECTED);
  });

  it('gives the same events however the stream is split', () => {
    for (let i = 0; i <= STREAM.length; i++) {
      for (const j of [i, Math.min(STREAM.length, i + 1), Math.min(STREAM.length, i + 7)]) {
        const parser = new SseParser();
        const events = [
          ...parser.push(STREAM.slice(0, i)),
          ...parser.push(STREAM.slice(i, j)),
          ...parser.push(STREAM.slice(j)),
        ];
        expect(events, `split at ${i}/${j}`).toEqual(EXPECTED);
      }
    }
  });

  it('feeds one character at a time', () => {
    const parser = new SseParser();
    const events = [...STREAM].flatMap((c) => parser.push(c));
    expect(events).toEqual(EXPECTED);
  });

  it('ignores id, retry and unknown fields, and blank events', () => {
    const events = new SseParser().push('id: 7\nretry: 10\nfoo: bar\n\n\n\nevent: x\n\ndata: y\n\n');
    expect(events).toEqual([{ event: 'message', data: 'y' }]);
  });

  it('strips exactly one space after the colon', () => {
    expect(new SseParser().push('data:  two spaces\n\n')).toEqual([{ event: 'message', data: ' two spaces' }]);
  });
});

describe('readSse', () => {
  it('decodes UTF-8 split across chunks', async () => {
    const bytes = new TextEncoder().encode('event: delta\ndata: {"text":"Nguyễn – ok"}\n\n');
    const events: SseEvent[] = [];
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const b of bytes) controller.enqueue(new Uint8Array([b]));
        controller.close();
      },
    });
    await readSse(body, (e) => events.push(e));
    expect(events).toEqual([{ event: 'delta', data: '{"text":"Nguyễn – ok"}' }]);
  });

  it('drops an event cut off before its blank line (fails closed)', async () => {
    const events: SseEvent[] = [];
    await readSse(bodyOf('event: delta\ndata: {"text":"a"}\n\n', 'event: done\ndata: {}\n'), (e) =>
      events.push(e),
    );
    expect(events.map((e) => e.event)).toEqual(['delta']);
  });

  it('rejects when the stream goes quiet', async () => {
    vi.useFakeTimers();
    try {
      const body = new ReadableStream<Uint8Array>({ start() {} });
      const done = readSse(body, () => {}, 1000);
      const check = expect(done).rejects.toThrow(/quiet/);
      await vi.advanceTimersByTimeAsync(1001);
      await check;
    } finally {
      vi.useRealTimers();
    }
  });
});
