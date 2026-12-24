import { retryDelay, waitForDelay } from '@cma/client';
import type { ConversationState } from '../model';
import { transientReadFailure } from '../loadAgent';
import { noteReplayWait } from '../transport/terminalTiming';
import type { Connection, StreamFact } from './connection';

/** After this time a lost stream is worth a notice, and a quiet new one counts as connected. */
export const SETTLED_MS = 2500;
const FIRST_WAIT_MS = 250;

export type StreamState = 'off' | 'open' | 'lost' | 'ended';

export interface StreamOwner {
  readonly conversation: () => ConversationState;
  readonly report: (fact: StreamFact) => void;
  readonly changed: (stream: StreamState) => void;
}

/**
 * Keeps one stream open. Whatever ends it, the next one starts where the conversation is, after a
 * wait that grows as long as nothing arrives. Only a refusal that no repetition changes ends it.
 */
export class Following {
  private failures = 0;
  /** Set while the next attempt waits after an ordinary end, when a hint may bring it forward. */
  private hurryUp?: () => void;

  constructor(
    private readonly connection: Connection,
    private readonly owner: StreamOwner,
  ) {}

  /** Runs until the signal ends it. Fails with the refusal, if there is one. */
  async run(signal: AbortSignal): Promise<void> {
    const notice = new LossNotice(this.owner.changed);
    let due: number | undefined;
    try {
      for (let attempt = 1; ; attempt += 1) {
        let progressed = false;
        let failure: unknown;
        try {
          const from = this.owner.conversation();
          await this.connection.follow({ signal, from }, (fact) => {
            const { cursor } = this.owner.conversation();
            this.owner.report(fact);
            progressed ||= this.owner.conversation().cursor > cursor;
            if (fact.type === 'accepted') notice.accepted();
            else notice.connected();
          });
        } catch (error) {
          if (signal.aborted) return;
          if (!transientReadFailure(error)) throw error;
          failure = error;
        }
        if (signal.aborted) return;
        notice.lost();
        const now = performance.now();
        // A hint that brought nothing does not move the regular attempt.
        if (failure !== undefined || progressed || due === undefined) {
          this.failures = progressed ? 1 : this.failures + 1;
          due = now + retryDelay(failure, this.failures, 'read', FIRST_WAIT_MS);
        }
        const wait = Math.max(0, due - now);
        noteReplayWait(attempt, failure === undefined ? 'eof' : 'error', wait);
        if (!(await this.wait(wait, signal, failure === undefined))) due = undefined;
        if (signal.aborted) return;
      }
    } finally {
      notice.stop();
    }
  }

  /** A command was accepted, so there may be news. An open stream brings them anyway. */
  hurry() {
    this.hurryUp?.();
  }

  /** Whether the wait was cut short. */
  private async wait(milliseconds: number, signal: AbortSignal, mayHurry: boolean) {
    const early = new AbortController();
    if (mayHurry) this.hurryUp = () => early.abort();
    try {
      await waitForDelay(milliseconds, AbortSignal.any([signal, early.signal]));
      return false;
    } catch {
      return early.signal.aborted;
    } finally {
      this.hurryUp = undefined;
    }
  }
}

/** Steady for the person who reads it, however often the server accepts and closes. */
class LossNotice {
  private lostAt?: number;
  private acceptedAt?: number;
  private shown: StreamState = 'off';
  private timer?: ReturnType<typeof setTimeout>;

  constructor(private readonly show: (stream: StreamState) => void) {}

  accepted() {
    this.acceptedAt = performance.now();
    if (this.lostAt === undefined) this.connected();
    else this.check();
  }

  connected() {
    this.lostAt = undefined;
    this.check();
  }

  lost() {
    this.lostAt ??= performance.now();
    this.acceptedAt = undefined;
    this.check();
  }

  stop() {
    clearTimeout(this.timer);
  }

  private check() {
    clearTimeout(this.timer);
    if (this.lostAt === undefined) return this.become('open');
    // While a new stream is open, only its own time counts. It may be the one that stays.
    const left = (this.acceptedAt ?? this.lostAt) + SETTLED_MS - performance.now();
    if (left > 0) this.timer = setTimeout(() => this.check(), left);
    else if (this.acceptedAt === undefined) this.become('lost');
    else this.connected();
  }

  private become(state: StreamState) {
    if (this.shown === state) return;
    this.shown = state;
    this.show(state);
  }
}
