import { retryDelay, waitForDelay } from '@cma/client';
import type { ConversationState } from '../model';
import { transientReadFailure } from '../loadAgent';
import { noteReplayWait } from '../transport/terminalTiming';
import type { Connection, StreamFact } from './connection';
import { SETTLED_MS } from './limits';

const FIRST_WAIT_MS = 250;

export type StreamState = 'off' | 'open' | 'lost' | 'ended';

export interface StreamOwner {
  readonly conversation: () => ConversationState;
  readonly report: (fact: StreamFact) => void;
  readonly changed: (stream: StreamState) => void;
  /** The server accepted a stream again. There may be news that streams do not carry. */
  readonly reconnected: () => void;
}

/**
 * Keeps one stream open. Whatever ends it, the next one starts where the conversation is, after a
 * wait that grows as long as nothing arrives. Only a refusal that no repetition changes ends it.
 * The waiting time goes on between two runs, so a server that asked for time gets it.
 */
export class Following {
  private failures = 0;
  /** The last failure. An ordinary end has none. */
  private failure?: unknown;
  /** When the next attempt is due, while a stream is lost. */
  private due?: number;
  /** Set while the next attempt waits after an ordinary end, when a hint may bring it forward. */
  private hurryUp?: () => void;

  constructor(
    private readonly connection: Connection,
    private readonly owner: StreamOwner,
  ) {}

  /** Runs until the signal ends it. Fails with the refusal, if there is one. */
  async run(signal: AbortSignal): Promise<void> {
    const notice = new LossNotice(this.owner.changed);
    let accepted = false;
    try {
      if (this.due !== undefined) {
        notice.lost();
        await this.wait(signal);
      }
      for (let attempt = 1; !signal.aborted; attempt += 1) {
        let progressed = false;
        this.failure = undefined;
        try {
          const from = this.owner.conversation();
          await this.connection.follow({ signal, from }, (fact) => {
            const { cursor } = this.owner.conversation();
            this.owner.report(fact);
            progressed ||= this.owner.conversation().cursor > cursor;
            if (fact.type === 'event') return notice.connected();
            notice.accepted();
            if (accepted) this.owner.reconnected();
            accepted = true;
          });
        } catch (error) {
          if (!signal.aborted && !transientReadFailure(error)) throw error;
          this.failure = error;
        }
        if (signal.aborted) {
          // Nothing was lost, so the next run connects at once.
          this.due = undefined;
          return;
        }
        notice.lost();
        // A hint that brought nothing does not move the regular attempt.
        if (this.failure !== undefined || progressed || this.due === undefined) {
          this.failures = progressed ? 1 : this.failures + 1;
          this.due = Date.now() + retryDelay(this.failure, this.failures, 'read', FIRST_WAIT_MS);
        }
        noteReplayWait(
          attempt,
          this.failure === undefined ? 'eof' : 'error',
          Math.max(0, this.due - Date.now()),
        );
        await this.wait(signal);
      }
    } finally {
      notice.stop();
    }
  }

  /** A command was accepted, so there may be news. An open stream brings them anyway. */
  hurry() {
    this.hurryUp?.();
  }

  private async wait(signal: AbortSignal) {
    const early = new AbortController();
    if (this.failure === undefined) this.hurryUp = () => early.abort();
    try {
      const left = Math.max(0, this.due! - Date.now());
      await waitForDelay(left, AbortSignal.any([signal, early.signal]));
      this.due = undefined;
    } catch {
      // Brought forward or ended. The time stays as it was.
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
