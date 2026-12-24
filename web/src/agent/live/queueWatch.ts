import { ApiError, retryDelay, serverDelay } from '@cma/client';
import { transientReadFailure } from '../loadAgent';
import type { ConversationState } from '../model';
import { queueObservationRevision } from '../queueObservationRevision';
import { rateLimitDelay } from '../transport/readRetry';
import type { Queue } from './connection';
import { DueRead } from './dueRead';
import type { QueueRow } from './input';

/** Another change often follows soon after one. */
const CHANGED_WAIT_MS = 2000;
const WAIT_MS = 10_000;
/** An older server does not have the list, and a new one can take its place at any time. */
const MISSING_WAIT_MS = 30_000;
/** A hint waits this long after the last reading, or until the next one is due anyway. */
const HINT_WAIT_MS = 2000;
/** Doubled by every failure. A list that was there once is less urgent than the first one. */
const FIRST_RETRY_MS = 1000;
const LATER_RETRY_MS = 2000;
const REVIEW_ATTEMPTS = 3;

export interface QueueOwner {
  /** Absent in the older protocol. Then nothing is read. */
  readonly queue: () => Queue | undefined;
  /** The list was read, or it could not be (`rows` is absent). */
  readonly showList: (rows?: readonly QueueRow[]) => void;
  /** The commands whose message needs a look by the owner. */
  readonly showReviews: (commandIds: readonly string[]) => void;
  /** `unreadable` has changed. */
  readonly changed: () => void;
  /** Ends everything if another account has answered. */
  readonly identityChanged: (error: unknown) => boolean;
}

/**
 * Reads what waits for an Agent, and which messages need a look by its owner. The stream says
 * nothing about either, so this class knows when it is worth asking. It asks for no status.
 */
export class QueueWatch {
  private failed = false;
  private epoch?: number;
  private permitted = false;
  /** What happened since the last reading began. */
  private news?: 'hint' | 'refresh';
  /** From when on a hint may start a reading. Absent until the first one ends, and during one. */
  private hintAt?: number;
  private listed?: string;
  private retryWait = FIRST_RETRY_MS;
  private failures = 0;
  private reviewFailures = 0;
  private running?: string;
  private revision?: string;
  private reply?: string;

  private readonly list = new DueRead((signal) => this.readList(signal));
  private readonly reviews = new DueRead((signal) => this.readReviews(signal));

  constructor(private readonly owner: QueueOwner) {}

  /** The list on the screen may be out of date, because the last reading failed. */
  get unreadable() {
    return this.failed;
  }

  /**
   * `epoch` is the page's number for the account and its rights. Without it nothing is read. Every
   * return reads the list at once. The reviews are read again only with another number.
   */
  permit(epoch?: number) {
    if (epoch !== undefined && epoch !== this.epoch) {
      this.close();
      this.epoch = epoch;
      this.askForReviews();
    }
    const permitted = epoch !== undefined;
    if (permitted && !this.permitted) this.list.request();
    this.permitted = permitted;
    this.list.permit(permitted);
    this.reviews.permit(permitted);
  }

  /** Another Agent is open now. The next visit reads everything, but not before a named time. */
  close() {
    this.permit();
    this.list.clear();
    this.reviews.clear();
    this.epoch = this.news = this.hintAt = this.listed = undefined;
    this.retryWait = FIRST_RETRY_MS;
    this.failures = 0;
    this.show(false);
  }

  /** Called for every change of the conversation, also for each part of an answer. */
  showConversation(conversation: ConversationState) {
    const { activeRunId, responseBinding } = conversation;
    const revision = queueObservationRevision(conversation);
    const reply = responseBinding && `${responseBinding.commandId}:${responseBinding.responseId}`;
    if (this.revision !== undefined) {
      if (activeRunId !== this.running) this.refresh();
      else if (revision !== this.revision) this.hint();
      if (reply !== this.reply) this.askForReviews();
    }
    this.running = activeRunId;
    this.revision = revision;
    this.reply = reply;
  }

  /**
   * The server has just taken something, or a lost stream is back. A reading that is under way
   * began before, so it does not count, and the next one follows at once.
   */
  readonly refresh = () => {
    this.news = 'refresh';
    this.list.request();
  };

  /** For a person. A list that is being read right now is recent enough. */
  readonly lookAgain = () => {
    if (this.hintAt !== undefined) this.list.request();
    this.askForReviews();
  };

  /** Something happened that can have changed the list. */
  private hint() {
    this.news ??= 'hint';
    if (this.hintAt !== undefined) this.list.request(this.hintAt);
  }

  private askForReviews() {
    this.reviewFailures = 0;
    this.reviews.request();
  }

  private show(failed: boolean) {
    if (this.failed === failed) return;
    this.failed = failed;
    this.owner.changed();
  }

  private async readList(signal: AbortSignal): Promise<number | undefined> {
    const queue = this.owner.queue();
    if (!queue) return;
    this.news = this.hintAt = undefined;
    let rows: readonly QueueRow[];
    try {
      rows = await queue.list(signal);
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      return this.unanswered(error);
    }
    if (!signal.aborted) return this.answered(rows);
  }

  private answered(rows: readonly QueueRow[]) {
    this.retryWait = LATER_RETRY_MS;
    this.failures = 0;
    if (this.news === 'refresh') return;
    this.show(false);
    this.owner.showList(rows);
    const listed = JSON.stringify(rows);
    const changed = listed !== this.listed;
    this.listed = listed;
    // Nothing can leave an empty list, and what comes into it is announced by something else.
    if (rows.length === 0 && this.running === undefined) return this.next();
    return this.next(rows.length > 0 && changed ? CHANGED_WAIT_MS : WAIT_MS);
  }

  private unanswered(error: unknown) {
    if (error instanceof ApiError && error.status === 404) {
      this.owner.showList();
      return this.next(MISSING_WAIT_MS, HINT_WAIT_MS);
    }
    this.retryWait = Math.min(this.retryWait * 2, WAIT_MS);
    this.failures += 1;
    const wait = rateLimitDelay(error, this.retryWait, this.failures);
    this.list.holdUntil(Date.now() + wait);
    this.show(true);
    this.owner.showList();
    return this.next(wait);
  }

  /** Without a time only a change or a person starts the next reading. */
  private next(wait?: number, hintWait = wait ?? HINT_WAIT_MS) {
    this.hintAt = Date.now() + hintWait;
    return this.news ? hintWait : wait;
  }

  /** A failure is not shown, because only this notice is missing then. */
  private async readReviews(signal: AbortSignal): Promise<number | undefined> {
    const queue = this.owner.queue();
    if (!queue) return;
    let commandIds: readonly string[];
    try {
      commandIds = await queue.reviews(signal);
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      const named = serverDelay(error);
      if (named !== undefined) this.reviews.holdUntil(Date.now() + named);
      this.reviewFailures += 1;
      if (!transientReadFailure(error) || this.reviewFailures >= REVIEW_ATTEMPTS) return;
      return retryDelay(error, this.reviewFailures, 'read');
    }
    if (!signal.aborted) this.owner.showReviews(commandIds);
  }
}
