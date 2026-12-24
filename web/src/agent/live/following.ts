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

/** What one run leaves to the next one, so that a server that asked for time gets it. */
interface Loss {
  /** Attempts in a row that brought nothing. */
  readonly failures: number;
  /** The last failure. An ordinary end has none. */
  readonly failure?: unknown;
  /** When the next attempt is due. Absent if nothing is lost, so the next run connects at once. */
  readonly due?: number;
}

/**
 * Keeps one stream open. Whatever ends it, the next one starts where the conversation is, after a
 * wait that grows as long as nothing arrives. Only a refusal that no repetition changes ends it.
 */
export class Following {
  private loss: Loss = { failures: 0 };
  private hint = this.newHint();

  constructor(
    private readonly connection: Connection,
    private readonly owner: StreamOwner,
  ) {}

  /** Runs until the signal ends it. Fails with the refusal, if there is one. */
  async run(signal: AbortSignal): Promise<void> {
    // The run before can still be busy with its end. This is all that is taken from it.
    let { failures, failure, due } = this.loss;
    const hint = this.newHint();
    this.hint = hint;
    const notice = new LossNotice(this.owner.changed);
    let accepted = false;
    try {
      if (due !== undefined) {
        notice.lost();
        due = await hint.wait(due, failure === undefined, signal);
      }
      for (let attempt = 1; !signal.aborted; attempt += 1) {
        this.loss = { failures };
        let progressed = false;
        failure = undefined;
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
          failure = error;
        }
        if (signal.aborted) return;
        notice.lost();
        // A hint that brought nothing does not move the regular attempt.
        if (failure !== undefined || progressed || due === undefined) {
          failures = progressed ? 1 : failures + 1;
          due = Date.now() + retryDelay(failure, failures, 'read', FIRST_WAIT_MS);
        }
        this.loss = { failures, failure, due };
        noteReplayWait(
          attempt,
          failure === undefined ? 'eof' : 'error',
          Math.max(0, due - Date.now()),
        );
        due = await hint.wait(due, failure === undefined, signal);
      }
    } finally {
      notice.stop();
    }
  }

  /**
   * There may be news. A stream that waits connects now. An open one brings them itself, unless
   * the running reply has `ended` and the stream closes before it says so.
   */
  hurry(ended = false) {
    this.hint.give(ended);
  }

  private newHint() {
    return new Hint(() => this.owner.conversation().activeRunId);
  }
}

/** Ends one wait of a run early, but never one after a failure. */
class Hint {
  /** The reply that has ended on the server. The next wait is over as long as it still runs here. */
  private ended?: string;
  private skip?: () => void;

  constructor(private readonly running: () => string | undefined) {}

  give(ended: boolean) {
    if (ended) this.ended = this.running();
    this.skip?.();
  }

  /** Gives the time back if the wait did not last until then. */
  async wait(due: number, early: boolean, signal: AbortSignal): Promise<number | undefined> {
    const skipped = new AbortController();
    if (early) this.skip = () => skipped.abort();
    if (this.ended !== undefined && this.ended === this.running()) this.skip?.();
    try {
      await waitForDelay(Math.max(0, due - Date.now()), AbortSignal.any([signal, skipped.signal]));
      return undefined;
    } catch {
      return due;
    } finally {
      this.skip = undefined;
      this.ended = undefined;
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
