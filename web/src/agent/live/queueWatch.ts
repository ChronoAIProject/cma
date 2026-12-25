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
/** A message of this tab can need a look at any time while the Agent works on it. */
const REVIEW_WAIT_MS = 30_000;
/** Only the next reading says that the look at a message from elsewhere is over. */
const REVIEWED_WAIT_MS = 60_000;

export interface QueueOwner {
  /** Absent in the older protocol. Then nothing is read. */
  readonly queue: () => Queue | undefined;
  /** The list was read, or it could not be (`rows` is absent). */
  readonly showList: (rows?: readonly QueueRow[]) => void;
  /** The list is asked for now. Other questions can go with it and share the account checks. */
  readonly listStarts: () => void;
  /** The server has named a time. Nothing else is asked before it either. */
  readonly held: (until: number) => void;
  /** The request for the reviews has just left, so their answer knows nothing newer. */
  readonly reviewsLeave: () => void;
  /**
   * The commands whose message needs a look by the owner. Gives whether they have to be read again,
   * because nothing else says that the look is over.
   */
  readonly showReviews: (commandIds: readonly string[]) => boolean;
  /** The Agent works on a message of this tab. */
  readonly worksForUs: () => boolean;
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
  /** What happened since the request of the last reading left. */
  private news?: 'hint' | 'refresh';
  /** From when on a hint may start a reading. Absent until the first one ends, and during one. */
  private hintAt?: number;
  private listed?: string;
  private retryWait = FIRST_RETRY_MS;
  private failures = 0;
  private reviewFailures = 0;
  private reviewAt = 0;
  /** The page shows a message that only the list of the reviews can tell about. */
  private reviewed = false;
  /** The last time that the server has named for the list or for a status. */
  private named = 0;
  private running?: string;
  private revision?: string;
  private reply?: string;
  /** The reply that ran when the request of the last reading left. */
  private asked?: string;

  /** A reading whose request has not left yet will see all that happens until then. */
  private readonly checking = new Set<'list' | 'reviews'>();
  private readonly list = new DueRead((signal) => this.readList(signal));
  private readonly reviews = new DueRead((signal) => this.readReviews(signal));

  constructor(private readonly owner: QueueOwner) {}

  /** The list on the screen may be out of date, because the last reading failed. */
  get unreadable() {
    return this.failed;
  }

  /** Neither the list nor a status is asked for before this time, also after the page was left. */
  get heldUntil() {
    return this.named;
  }

  /**
   * `epoch` is the page's number for the account and its rights. Without it nothing is read. Every
   * return reads the list at once. The reviews are read too if the number is another one, or if
   * the page shows one of them.
   */
  permit(epoch?: number) {
    if (epoch !== undefined && epoch !== this.epoch) {
      this.close();
      this.epoch = epoch;
      this.askForReviews();
    }
    const permitted = epoch !== undefined;
    if (permitted && !this.permitted) {
      this.list.request();
      if (this.reviewed) this.askForReviews();
    }
    this.permitted = permitted;
    this.list.permit(permitted);
    this.reviews.permit(permitted);
  }

  /** Another Agent is open now. The next visit reads everything, but not before a named time. */
  close() {
    this.permit();
    this.list.clear();
    this.reviews.clear();
    this.checking.clear();
    this.epoch = this.news = this.hintAt = this.listed = undefined;
    this.retryWait = FIRST_RETRY_MS;
    this.failures = 0;
    this.reviewed = false;
    this.show(false);
  }

  /** Called for every change of the conversation, also for each part of an answer. */
  showConversation(conversation: ConversationState) {
    const { activeRunId, responseBinding } = conversation;
    const revision = queueObservationRevision(conversation);
    const reply = responseBinding && `${responseBinding.commandId}:${responseBinding.responseId}`;
    const before = { running: this.running, revision: this.revision, reply: this.reply };
    this.running = activeRunId;
    this.revision = revision;
    this.reply = reply;
    if (before.revision === undefined) {
      // What the load finds out has happened before the list was asked for.
      this.asked = activeRunId;
      if (activeRunId !== undefined) this.list.request(Date.now() + WAIT_MS);
      return;
    }
    if (reply !== before.reply) this.askForReviews();
    // A list that is being read is out of date only if another reply runs when it is there.
    if (activeRunId !== before.running && this.hintAt !== undefined) this.refresh();
    else if (revision !== before.revision) this.hint();
  }

  /**
   * The server has just taken something, or a lost stream is back. An answer that is under way can
   * be older, so it does not count, and the next reading follows at once.
   */
  readonly refresh = () => {
    if (this.checking.has('list')) return;
    this.news = 'refresh';
    this.list.request();
  };

  /** For a person. A list that is being read right now is recent enough. */
  readonly lookAgain = () => {
    if (this.hintAt !== undefined) this.list.request();
    this.askForReviews();
  };

  /** The server has named a time in the answer to another question. */
  readonly hold = (until: number) => {
    this.named = Math.max(this.named, until);
    this.list.holdUntil(until);
    this.reviews.holdUntil(until);
  };

  /** Something happened that can have changed the list. */
  private hint() {
    if (this.checking.has('list')) return;
    this.news ??= 'hint';
    if (this.hintAt !== undefined) this.list.request(this.hintAt);
  }

  private askForReviews() {
    this.reviewFailures = 0;
    if (!this.checking.has('reviews')) this.reviews.request();
  }

  private show(failed: boolean) {
    if (this.failed === failed) return;
    this.failed = failed;
    this.owner.changed();
  }

  private async ask<Answer>(
    kind: 'list' | 'reviews',
    read: (signal: AbortSignal, leaves: () => void) => Promise<Answer>,
    signal: AbortSignal,
  ): Promise<Answer> {
    const leaves = () => {
      if (signal.aborted || !this.checking.delete(kind)) return;
      if (kind === 'list') this.asked = this.running;
      else this.owner.reviewsLeave();
    };
    this.checking.add(kind);
    try {
      return await read(signal, leaves);
    } finally {
      leaves();
    }
  }

  private async readList(signal: AbortSignal): Promise<number | undefined> {
    const queue = this.owner.queue();
    if (!queue) return;
    // Both start in the same moment, so they share the checks of the account.
    if (this.running !== undefined && Date.now() >= this.reviewAt && this.owner.worksForUs())
      this.askForReviews();
    this.owner.listStarts();
    this.news = this.hintAt = undefined;
    let rows: readonly QueueRow[];
    try {
      rows = await this.ask('list', queue.list, signal);
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      return this.unanswered(error);
    }
    if (!signal.aborted) return this.answered(rows);
  }

  private answered(rows: readonly QueueRow[]) {
    this.retryWait = LATER_RETRY_MS;
    this.failures = 0;
    if (this.news === 'refresh' || this.running !== this.asked) return 0;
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
    if (serverDelay(error) !== undefined) {
      this.named = Math.max(this.named, Date.now() + wait);
      this.owner.held(this.named);
    }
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
    this.reviewAt = Date.now() + REVIEW_WAIT_MS;
    let commandIds: readonly string[];
    try {
      commandIds = await this.ask('reviews', queue.reviews, signal);
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      const named = serverDelay(error);
      if (named !== undefined) this.reviews.holdUntil(Date.now() + named);
      this.reviewFailures += 1;
      if (!transientReadFailure(error) || this.reviewFailures >= REVIEW_ATTEMPTS)
        return this.nextReviews();
      return retryDelay(error, this.reviewFailures, 'read');
    }
    if (signal.aborted) return;
    this.reviewed = this.owner.showReviews(commandIds);
    return this.nextReviews();
  }

  private nextReviews() {
    return this.reviewed ? REVIEWED_WAIT_MS : undefined;
  }
}
