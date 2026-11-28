import { spawn } from 'node:child_process';

/** The part of a ChildProcess this module uses, so tests can provide a fake one. */
export interface PasteHelperProcess {
  stdin: { write(chunk: string): boolean; on(event: 'error', listener: (error: Error) => void): unknown } | null;
  stdout: { on(event: 'data', listener: (chunk: Buffer | string) => void): unknown } | null;
  on(event: 'exit', listener: (code: number | null, signal: string | null) => void): unknown;
  on(event: 'error', listener: (error: Error) => void): unknown;
  kill(): boolean;
}

export type SpawnPasteHelper = (command: string, args: readonly string[]) => PasteHelperProcess;

/** The helper answers in a few milliseconds; anything slower means it is stuck. */
export const PASTE_ACK_TIMEOUT_MS = 1_000;

/**
 * Runs inside one long lived `osascript` process. It blocks on stdin and, for each `paste` line,
 * posts Cmd+V as a Quartz keyboard event (virtual key 9 is V, 0x100000 is the Command flag) and
 * answers `ok`. Loading the JavaScript for Automation runtime and the CoreGraphics bridge happens
 * once at startup instead of on every paste.
 *
 * When Clippo exits, stdin closes, `availableData` returns empty data and the script ends, so the
 * helper never outlives the app.
 */
export const PASTE_SERVER_SCRIPT = [
  'function run() {',
  "  ObjC.import('CoreGraphics');",
  '  const stdin = $.NSFileHandle.fileHandleWithStandardInput;',
  '  const stdout = $.NSFileHandle.fileHandleWithStandardOutput;',
  '  const source = $.CGEventSourceCreate(0);',
  "  const reply = (text) => stdout.writeData($(text + '\\n').dataUsingEncoding($.NSUTF8StringEncoding));",
  '  for (;;) {',
  '    const data = stdin.availableData;',
  '    if (data.length === 0) return;',
  '    const text = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;',
  "    for (const line of text.split('\\n')) {",
  "      if (line.trim() !== 'paste') continue;",
  '      for (const keyDown of [true, false]) {',
  '        const event = $.CGEventCreateKeyboardEvent(source, 9, keyDown);',
  '        $.CGEventSetFlags(event, 0x100000);',
  '        $.CGEventPost(0, event);',
  '      }',
  "      reply('ok');",
  '    }',
  '  }',
  '}',
].join('\n');

/**
 * - `sent`: the helper posted Cmd+V.
 * - `unavailable`: the helper is not running; the caller may use another way to paste.
 * - `timeout`: the helper did not answer in time. It may or may not have pasted, so the caller
 *   must not try again (that could paste twice). The helper is restarted for the next paste.
 */
export type WarmPasteOutcome = 'sent' | 'unavailable' | 'timeout';

const defaultSpawn: SpawnPasteHelper = (command, args) =>
  spawn(command, [...args], { stdio: ['pipe', 'pipe', 'ignore'] });

interface PendingPaste {
  resolve: (outcome: WarmPasteOutcome) => void;
  timer: ReturnType<typeof setTimeout>;
}

/**
 * Keeps an `osascript` process warm so a paste does not pay for starting one.
 *
 * Starting `osascript -l JavaScript` and bridging CoreGraphics costs a noticeable part of the
 * time between a click and the text appearing. The helper is started once, ahead of time, and
 * restarted lazily if it dies.
 */
export class WarmPasteKeystroke {
  private process: PasteHelperProcess | null = null;
  private pending: PendingPaste[] = [];
  private buffered = '';

  constructor(
    private readonly spawnHelper: SpawnPasteHelper = defaultSpawn,
    private readonly ackTimeoutMs = PASTE_ACK_TIMEOUT_MS,
  ) {}

  /** Starts the helper ahead of the first paste. Safe to call again. */
  start(): void {
    if (this.process) return;
    let helper: PasteHelperProcess;
    try {
      helper = this.spawnHelper('osascript', ['-l', 'JavaScript', '-e', PASTE_SERVER_SCRIPT]);
    } catch {
      return; // send() reports 'unavailable' and the caller falls back.
    }
    this.process = helper;
    this.buffered = '';

    const isCurrent = (): boolean => this.process === helper;
    helper.stdout?.on('data', (chunk) => {
      if (isCurrent()) this.onOutput(chunk.toString());
    });
    const onGone = (): void => {
      if (!isCurrent()) return;
      this.process = null;
      this.settleAll('unavailable');
    };
    helper.on('exit', onGone);
    helper.on('error', onGone);
    // Writing to a helper that just died emits EPIPE on stdin. Unhandled, it would crash the app.
    helper.stdin?.on('error', onGone);
  }

  send(): Promise<WarmPasteOutcome> {
    this.start();
    const helper = this.process;
    if (!helper?.stdin) return Promise.resolve('unavailable');

    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.pending = this.pending.filter((entry) => entry.timer !== timer);
        resolve('timeout');
        this.restart();
      }, this.ackTimeoutMs);
      this.pending.push({ resolve, timer });
      try {
        helper.stdin?.write('paste\n');
      } catch {
        this.restart();
      }
    });
  }

  stop(): void {
    const helper = this.process;
    this.process = null;
    this.settleAll('unavailable');
    helper?.kill();
  }

  private restart(): void {
    this.stop();
    this.start();
  }

  private onOutput(chunk: string): void {
    this.buffered += chunk;
    const lines = this.buffered.split('\n');
    this.buffered = lines.pop() ?? '';
    for (const line of lines) {
      if (line.trim() !== 'ok') continue;
      const next = this.pending.shift();
      if (!next) continue;
      clearTimeout(next.timer);
      next.resolve('sent');
    }
  }

  private settleAll(outcome: WarmPasteOutcome): void {
    const pending = this.pending;
    this.pending = [];
    for (const { resolve, timer } of pending) {
      clearTimeout(timer);
      resolve(outcome);
    }
  }
}

/**
 * Sends Cmd+V through the warm helper, or through `fallback` (a one-shot `osascript`) when the
 * helper is not available. After a timeout it does not retry, because the first attempt may have
 * pasted already and a second one would paste twice.
 */
export async function pasteThroughWarmHelper(
  warm: Pick<WarmPasteKeystroke, 'send'> | null,
  fallback: () => Promise<boolean>,
): Promise<boolean> {
  const outcome = warm ? await warm.send() : 'unavailable';
  if (outcome === 'sent') return true;
  if (outcome === 'timeout') return false;
  return fallback();
}
