import { EventEmitter } from 'node:events';
import { PassThrough } from 'node:stream';
import { describe, expect, it } from 'vitest';
import {
  PASTE_SERVER_SCRIPT,
  pasteThroughWarmHelper,
  WarmPasteKeystroke,
  type PasteHelperProcess,
} from './warmPasteKeystroke';

/** Stands in for the `osascript` paste helper. By default it answers `ok` to every `paste` line. */
class FakeHelper extends EventEmitter implements PasteHelperProcess {
  readonly stdin = new PassThrough();
  readonly stdout = new PassThrough();
  received: string[] = [];
  killed = false;

  constructor(answers: boolean) {
    super();
    this.stdin.on('data', (chunk: Buffer) => {
      const lines = chunk.toString().split('\n').filter(Boolean);
      this.received.push(...lines);
      if (answers) lines.forEach(() => this.stdout.write('ok\n'));
    });
  }

  kill(): boolean {
    this.killed = true;
    return true;
  }
}

function setup(options: { answers?: boolean; ackTimeoutMs?: number } = {}) {
  const helpers: FakeHelper[] = [];
  const spawned: (readonly string[])[] = [];
  const warm = new WarmPasteKeystroke((command, args) => {
    spawned.push([command, ...args]);
    const helper = new FakeHelper(options.answers ?? true);
    helpers.push(helper);
    return helper;
  }, options.ackTimeoutMs ?? 1_000);
  return { warm, helpers, spawned };
}

describe('WarmPasteKeystroke', () => {
  it('starts one osascript helper ahead of time and reuses it for every paste', async () => {
    const { warm, helpers, spawned } = setup();
    warm.start();
    warm.start();

    expect(await warm.send()).toBe('sent');
    expect(await warm.send()).toBe('sent');
    expect(spawned).toEqual([['osascript', '-l', 'JavaScript', '-e', PASTE_SERVER_SCRIPT]]);
    expect(helpers[0].received).toEqual(['paste', 'paste']);
  });

  it('posts Cmd+V with CoreGraphics and answers on stdout', () => {
    expect(PASTE_SERVER_SCRIPT).toContain('CGEventCreateKeyboardEvent(source, 9, keyDown)');
    expect(PASTE_SERVER_SCRIPT).toContain('0x100000');
    expect(PASTE_SERVER_SCRIPT).toContain("reply('ok')");
  });

  it('reports a timeout without a second attempt, and restarts the helper for the next paste', async () => {
    const { warm, helpers } = setup({ answers: false, ackTimeoutMs: 20 });

    expect(await warm.send()).toBe('timeout');
    expect(helpers[0].killed).toBe(true);
    expect(helpers).toHaveLength(2);
    expect(helpers[0].received).toEqual(['paste']);
  });

  it('reports unavailable when the helper exits before answering, then starts a new one', async () => {
    const { warm, helpers } = setup({ answers: false });
    warm.start();
    const pending = warm.send();
    helpers[0].emit('exit', 1, null);

    expect(await pending).toBe('unavailable');
    const next = warm.send();
    helpers[1].stdout.write('ok\n');
    expect(await next).toBe('sent');
  });

  it('survives a write error on stdin instead of crashing', async () => {
    const { warm, helpers } = setup({ answers: false });
    warm.start();
    const pending = warm.send();
    helpers[0].stdin.emit('error', new Error('write EPIPE'));

    expect(await pending).toBe('unavailable');
  });

  it('reports unavailable when osascript cannot be spawned', async () => {
    const warm = new WarmPasteKeystroke(() => {
      throw new Error('spawn osascript ENOENT');
    });
    expect(await warm.send()).toBe('unavailable');
  });

  it('kills the helper on stop', () => {
    const { warm, helpers } = setup();
    warm.start();
    warm.stop();

    expect(helpers[0].killed).toBe(true);
  });
});

describe('pasteThroughWarmHelper', () => {
  const fallback = (result: boolean) => {
    const calls = { count: 0 };
    return { calls, run: async () => { calls.count++; return result; } };
  };

  it('uses the warm helper when it answers', async () => {
    const one = fallback(true);
    expect(await pasteThroughWarmHelper({ send: async () => 'sent' }, one.run)).toBe(true);
    expect(one.calls.count).toBe(0);
  });

  it('falls back to a one-shot osascript when the helper is unavailable or absent', async () => {
    const one = fallback(true);
    expect(await pasteThroughWarmHelper({ send: async () => 'unavailable' }, one.run)).toBe(true);
    expect(await pasteThroughWarmHelper(null, one.run)).toBe(true);
    expect(one.calls.count).toBe(2);
  });

  it('never retries after a timeout, so an entry cannot be pasted twice', async () => {
    const one = fallback(true);
    expect(await pasteThroughWarmHelper({ send: async () => 'timeout' }, one.run)).toBe(false);
    expect(one.calls.count).toBe(0);
  });
});
