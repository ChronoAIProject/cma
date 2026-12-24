/** A timer that is set for longer runs at once. */
export const LONGEST_TIMER_MS = 2 ** 31 - 1;

/**
 * One kind of read. It runs when it is due, never twice at once, only while it is permitted and
 * not before a time that the server has named. Whoever asks for it only says that it is due.
 */
export class DueRead {
  private due?: number;
  private earliest = 0;
  private permitted = false;
  private running?: AbortController;
  private timer?: ReturnType<typeof setTimeout>;

  /** The read gives the time in milliseconds after which it wants to run again, if it does. */
  constructor(private readonly read: (signal: AbortSignal) => Promise<number | undefined>) {}

  get owed() {
    return this.due !== undefined || this.running !== undefined;
  }

  get held() {
    return this.earliest > Date.now();
  }

  /** Runs at this time, or right after the run that is going on. */
  request(at = Date.now()) {
    this.due = Math.min(this.due ?? Infinity, at);
    this.watch();
  }

  /** Nobody may run it before this time. Of several times the latest counts. */
  holdUntil(time: number) {
    this.earliest = Math.max(this.earliest, time);
  }

  permit(permitted: boolean) {
    if (this.permitted === permitted) return;
    this.permitted = permitted;
    if (!permitted && this.running) {
      // A read that is cut off here is still owed. Every other waiting time goes on.
      this.cut();
      this.due = Date.now();
    }
    this.watch();
  }

  clear() {
    this.cut();
    this.due = undefined;
    this.watch();
  }

  private cut() {
    const running = this.running;
    this.running = undefined;
    running?.abort();
  }

  private watch() {
    clearTimeout(this.timer);
    if (!this.permitted || this.running || this.due === undefined) return;
    const wait = Math.max(this.due, this.earliest) - Date.now();
    if (wait <= 0) void this.run();
    else this.timer = setTimeout(() => this.watch(), Math.min(wait, LONGEST_TIMER_MS));
  }

  private async run() {
    const run = new AbortController();
    this.running = run;
    this.due = undefined;
    const next = await this.read(run.signal);
    if (this.running !== run) return;
    this.running = undefined;
    // A read that failed can leave requests behind that nobody waits for any more.
    run.abort();
    if (next === undefined) this.watch();
    else this.request(Date.now() + next);
  }
}
