import type { AgentDetail, SandboxEvent } from '../../api/types';
import type { AgentResourceState } from '../controllerTypes';
import { transientReadFailure } from '../loadAgent';
import { retrySchedule } from '../transport/readRetry';
import type { Connection } from './connection';
import { DueRead } from './dueRead';
import { historyOf, isReady } from './readyState';

/** Hints do not ask more often than this. */
const PAUSE_MS = 1000;
const STEP_MS = 1500;
const RETRY_MS = 5000;

/** What was read in this visit about an Agent that the server prepares. */
export interface PreparationView {
  /** Whether it is being prepared. */
  readonly active: boolean;
  /** The begin of the last read that the server answered, and the page's number for the account. */
  readonly read?: { readonly startedAt: number; readonly epoch: number };
  /** The last step that was read completely. Every step is a new object. */
  readonly step?: { readonly status: AgentDetail['status'] };
  /** Why the server could not be asked, or why the last step could not be read. */
  readonly failure?: unknown;
}

export const notPrepared: PreparationView = { active: false };

/** Reads the events of a Sandbox that come after the known ones. */
export type ReadSandboxEvents = (
  sandboxId: string,
  signal: AbortSignal,
  known?: readonly SandboxEvent[],
) => Promise<readonly SandboxEvent[]>;

export interface PreparationOwner {
  readonly state: () => AgentResourceState;
  readonly update: (change: (current: AgentResourceState) => AgentResourceState) => void;
  readonly show: (view: PreparationView) => void;
  readonly connection: () => Connection | undefined;
  /** The page's own number for the account and its rights. */
  readonly epoch: () => number;
  /** Starts together with other reads that share the check of the account. */
  readonly soon: (start: () => void) => void;
  /** Completes the conversation that is held. The account is checked before anything is shown. */
  readonly complete: (signal: AbortSignal, onChecked: () => void) => Promise<void>;
  /** Ends everything if another account has answered. */
  readonly identityChanged: (error: unknown) => boolean;
  readonly failed: (error: unknown) => void;
}

/**
 * Asks how the preparation of an Agent goes, as long as nobody but the server knows. The
 * conversation is read again only if something changed. The events of the Sandbox follow each step.
 */
export class Preparation {
  private view = notPrepared;
  private permitted = false;
  /** Answers in a row that said the same. */
  private unchanged = 0;
  private failures = 0;
  private eventFailures = 0;

  private readonly progress = new DueRead((signal) => this.ask(signal));
  private readonly events = new DueRead((signal) => this.follow(signal));

  constructor(
    private readonly owner: PreparationOwner,
    private readonly readSandboxEvents: ReadSandboxEvents,
  ) {}

  permit(permitted: boolean) {
    this.permitted = permitted;
    this.progress.permit(permitted);
    this.changed();
  }

  /** Looks at the state again. */
  changed() {
    const state = this.owner.state();
    const complete = isReady(state) && historyOf(state) === 'complete';
    this.events.permit(this.permitted && complete);
    const active = complete && isPreparing(state.detail);
    if (active === this.view.active) return;
    this.unchanged = 0;
    this.failures = 0;
    if (active) {
      // A second preparation has nothing to do with what the first one has shown.
      this.show({ active });
      this.owner.soon(() => this.view.active && this.progress.request());
    } else {
      this.show({ ...this.view, active });
      this.progress.clear();
    }
  }

  /** The stream says that there is news. */
  hint() {
    if (this.view.active) this.progress.request();
  }

  /** Another Agent is open now. What was read says nothing about the next visit. */
  leave() {
    this.events.clear();
    this.show({ active: this.view.active });
  }

  private show(view: PreparationView) {
    this.view = view;
    this.owner.show(view);
  }

  private async ask(signal: AbortSignal): Promise<number | undefined> {
    const state = this.owner.state();
    const connection = this.owner.connection();
    if (!isReady(state) || !connection) return;
    try {
      let news: AgentDetail | undefined;
      // The older stream does not say what becomes of a first message, so it is always loaded.
      if (state.detail.status === 'starting' || !connection.answer) {
        const startedAt = performance.now();
        const detail = await connection.readDetail(signal);
        if (!sameLocation(detail, state.detail))
          throw new Error('Agent projections changed identity.');
        this.failures = 0;
        const read = { startedAt, epoch: this.owner.epoch() };
        if (samePreparation(detail, state.detail)) {
          this.show({ ...this.view, read, failure: undefined });
          return this.later(preparationBackoff(this.unchanged++), PAUSE_MS);
        }
        // What is new is read completely now, and only that takes a failure back.
        this.show({ ...this.view, read });
        news = detail;
      }
      await this.owner.complete(signal, () => {
        // The new step is shown while the conversation is still being read.
        if (news && awaitsFirstMessage(news)) this.showProgress(news);
      });
      this.failures = 0;
      this.unchanged = 0;
      const reached = this.owner.state();
      if (!isReady(reached)) return;
      this.show({ ...this.view, step: { status: reached.detail.status }, failure: undefined });
      this.events.request();
      if (signal.aborted) return;
      return this.later(STEP_MS);
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      this.owner.failed(error);
      this.show({ ...this.view, failure: error });
      return this.later(retrySchedule(error, ++this.failures, RETRY_MS).next);
    }
  }

  /** Asks again after this time. A hint may bring that forward, but not by more than `pause`. */
  private later(wait: number, pause = wait) {
    this.progress.holdUntil(Date.now() + Math.min(wait, pause));
    return wait;
  }

  private showProgress(detail: AgentDetail) {
    this.owner.update((current) =>
      isReady(current) && Date.parse(current.detail.updatedAt) <= Date.parse(detail.updatedAt)
        ? { ...current, detail }
        : current,
    );
  }

  private async follow(signal: AbortSignal): Promise<number | undefined> {
    const state = this.owner.state();
    if (!isReady(state)) return;
    try {
      const { sandbox } = state.detail;
      const sandboxEvents = await this.readSandboxEvents(sandbox.id, signal, state.sandboxEvents);
      signal.throwIfAborted();
      this.eventFailures = 0;
      this.owner.update((current) => (isReady(current) ? { ...current, sandboxEvents } : current));
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      if (transientReadFailure(error))
        return retrySchedule(error, ++this.eventFailures, RETRY_MS).next;
    }
  }
}

function awaitsFirstMessage({ firstMessage }: AgentDetail) {
  return (
    firstMessage !== undefined &&
    !['completed', 'failed', 'recovery_required'].includes(firstMessage.state)
  );
}

function isPreparing(detail: AgentDetail) {
  return detail.status === 'starting' || awaitsFirstMessage(detail);
}

function samePreparation(left: AgentDetail, right: AgentDetail) {
  return (
    left.status === right.status &&
    left.sandbox.status === right.sandbox.status &&
    JSON.stringify(left.firstMessage) === JSON.stringify(right.firstMessage)
  );
}

function sameLocation(left: AgentDetail, right: AgentDetail) {
  return (
    left.id === right.id &&
    left.workspace.id === right.workspace.id &&
    left.sandbox.id === right.sandbox.id &&
    left.worktree.id === right.worktree.id
  );
}

export function preparationBackoff(attempt: number) {
  return Math.min(1000 * 2 ** Math.min(attempt, 3), 5000) * (0.9 + Math.random() * 0.2);
}
