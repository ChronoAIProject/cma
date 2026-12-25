import { commandIsTerminal, serverDelay, type V2CommandStatus } from '@cma/client';
import type { AgentResourceState } from '../controllerTypes';
import { transientReadFailure } from '../loadAgent';
import type { AgentV2Session } from '../transport/client';
import type { ControlRecord } from '../transport/controlRecord';
import { rateLimitDelay } from '../transport/readRetry';
import type { Commands } from './connection';
import { DueRead } from './dueRead';
import type { StopEnd } from './LiveAgent';
import type { InputMessage } from './input';
import { isReady } from './readyState';
import { acceptedAction, savedStops, unansweredStop, type AcceptedAction } from './savedStop';
import type { StopEvent, StopTarget } from './stop';

/** Without progress the wait doubles, up to the longest one. */
const FIRST_WAIT_MS = 1000;
const LONGEST_WAIT_MS = 10_000;
/** A Stop is often done at once, so it is asked about once more before the regular time. */
const EARLY_WAIT_MS = 250;
const EARLY_WITHIN_MS = 3000;

/** What a person has to know about an accepted action beside the state of Stop. */
export type ActionProblem = 'failed' | 'unreadable' | 'only-message-kept';

export interface ActionOwner {
  readonly state: () => AgentResourceState;
  readonly commands: () => Commands | undefined;
  /** One of them can stop a response. */
  readonly messages: () => readonly InputMessage[];
  readonly running: () => StopTarget | undefined;
  readonly undelivered: () => readonly string[];
  /** Whether a person's request about Stop is on its way. It learns the answer itself. */
  readonly requesting: () => boolean;
  readonly report: (event: StopEvent) => void;
  readonly beginCheck: (target: StopTarget) => (end: StopEnd) => void;
  readonly hurryStream: (ended?: boolean) => void;
  /** `problem` may have changed. */
  readonly changed: () => void;
  /** Ends everything if another account has answered. */
  readonly identityChanged: (error: unknown) => boolean;
}

/**
 * Asks what became of the last accepted action until the server gives a final answer, and looks
 * once for the answer to a Stop that was saved without one. Nothing here sends an action.
 */
export class ActionWatch {
  private session?: AgentV2Session;
  private action?: AcceptedAction;
  private known?: ActionProblem;
  /** The server would not say what became of the action, so the question has stopped. */
  private unreadable = false;
  /** The Stop that had no answer when the page began to look, or looked again. */
  private unchecked?: ControlRecord;
  private wait = FIRST_WAIT_MS;
  private failures = 0;
  private progress?: string;
  /** The early question does not move the regular one, which is due then. */
  private regularAt = 0;
  private earlyUntil = 0;
  /** The commands whose acceptance and whose end the stream was hurried for. */
  private accepted?: string;
  private ended?: string;

  private readonly status = new DueRead((signal) => this.ask(signal));
  private readonly lookup = new DueRead((signal) => this.find(signal));

  constructor(private readonly owner: ActionOwner) {}

  get problem(): ActionProblem | undefined {
    // What became of a Stop is of no interest any more once its response has ended.
    return this.action?.cancel && !this.isRunning(this.action) ? undefined : this.known;
  }

  permit(permitted: boolean) {
    // Nobody waits for the early answer any more. The regular question is still owed.
    if (!permitted) this.earlyUntil = 0;
    this.status.permit(permitted);
    this.lookup.permit(permitted);
  }

  /**
   * The next `changed` looks up a Stop that has no answer now. A status that could not be read is
   * asked for once more.
   */
  lookAgain() {
    const records = this.session?.journal.saved;
    this.unchecked = records && unansweredStop(records);
    if (this.unreadable) this.status.request();
    this.unreadable = false;
  }

  /** The server has named this time, to a person or to the lookup itself. */
  holdLookup(until: number) {
    this.lookup.holdUntil(until);
  }

  /** Another Agent is open now. The next visit asks for everything that is still open. */
  close() {
    this.permit(false);
    this.status.clear();
    this.lookup.clear();
    this.session = undefined;
  }

  /**
   * Looks at the saved records again. The same action keeps its waiting time, unless the
   * conversation was `renewed`.
   */
  changed(renewed = false) {
    const state = this.owner.state();
    const session = isReady(state) ? state.v2 : undefined;
    const records = session?.journal.saved;
    if (session !== this.session) this.accepted = this.ended = undefined;
    const again = renewed || session !== this.session;
    if (again) {
      this.session = session;
      this.lookup.clear();
      this.unchecked = records && unansweredStop(records);
    }
    const action =
      records && acceptedAction(records, this.owner.undelivered(), this.owner.messages());
    const other = action?.commandId !== this.action?.commandId || action?.key !== this.action?.key;
    if (other || again) this.follow(action, other);
    if (!this.unchecked || this.owner.requesting() || this.lookup.owed) return;
    // A person can have repeated it meanwhile, or the response has ended.
    if (records && unansweredStop(records)?.key === this.unchecked.key) this.lookup.request();
    else this.unchecked = undefined;
  }

  private follow(action: AcceptedAction | undefined, other: boolean) {
    this.status.clear();
    this.action = action;
    this.unreadable = false;
    this.wait = FIRST_WAIT_MS;
    this.failures = 0;
    this.progress = undefined;
    this.regularAt = 0;
    this.earlyUntil = 0;
    if (other) this.show(undefined);
    if (action) this.status.request();
  }

  private show(problem: ActionProblem | undefined) {
    if (this.known === problem) return;
    this.known = problem;
    this.owner.changed();
  }

  private isRunning({ cancel, responseId, turnSequence }: AcceptedAction) {
    const running = this.owner.running();
    return cancel && running?.responseId === responseId && running.turn === String(turnSequence);
  }

  private historyComplete() {
    const state = this.owner.state();
    return isReady(state) && !state.historyLoading && !state.historyUnavailable;
  }

  private async ask(signal: AbortSignal): Promise<number | undefined> {
    const { action, regularAt } = this;
    const commands = this.owner.commands();
    if (!action || !commands) return;
    const stopping = this.isRunning(action);
    // Before the history is complete, nobody knows whether its response has ended.
    if (action.cancel && !stopping && this.historyComplete()) return;
    const left = regularAt - Date.now();
    this.regularAt = 0;
    if (left > 0 && (!stopping || Date.now() > this.earlyUntil)) return left;
    if (stopping && this.accepted !== action.commandId) {
      this.accepted = action.commandId;
      if (!action.withMessage) this.earlyUntil = Date.now() + EARLY_WITHIN_MS;
      this.owner.hurryStream();
    }
    try {
      const command = await commands.status(action.commandId, signal);
      if (command.turn_sequence !== null && command.turn_sequence !== action.turnSequence)
        throw new Error('The action receipt changed its conversation target.');
      this.changed();
      // The conversation itself has said meanwhile what became of the response.
      if (signal.aborted || (stopping && !this.isRunning(action))) return;
      this.answered(action, command);
      if (signal.aborted || commandIsTerminal(command)) return;
      return this.nextAfter(command, regularAt, stopping);
    } catch (error) {
      if (signal.aborted || this.owner.identityChanged(error)) return;
      this.changed();
      if (!signal.aborted) return this.failed(action, error, signal);
    }
  }

  private answered(action: AcceptedAction, command: V2CommandStatus) {
    const failed = command.status === 'failed' || command.status === 'cancelled';
    const completed = command.status === 'completed' && command.turn_sequence !== null;
    const delivered =
      completed &&
      (command.delivery === 'write_confirmed' || command.delivery === 'execution_observed');
    const problem = action.withMessage ? 'only-message-kept' : action.cancel ? undefined : 'failed';
    this.show(failed ? problem : undefined);
    if (completed && this.isRunning(action) && this.ended !== action.commandId) {
      this.ended = action.commandId;
      this.owner.hurryStream(true);
    }
    // Last, because it can make another request the current Stop.
    this.report(action, failed ? 'failed' : delivered ? 'delivered' : 'pending');
  }

  private nextAfter(command: V2CommandStatus, regularAt: number, stopping: boolean) {
    const { earlyUntil } = this;
    this.earlyUntil = 0;
    this.failures = 0;
    const left = regularAt - Date.now();
    if (left > 0) return left;
    const { status, delivery, observed_cursor, turn_sequence } = command;
    const progress = JSON.stringify([status, delivery, observed_cursor, turn_sequence]);
    this.wait =
      progress === this.progress ? Math.min(this.wait * 2, LONGEST_WAIT_MS) : FIRST_WAIT_MS;
    this.progress = progress;
    // Once is enough, also if this was the early question and came too late.
    if (!stopping || regularAt > 0 || Date.now() + EARLY_WAIT_MS > earlyUntil) return this.wait;
    this.earlyUntil = earlyUntil;
    this.regularAt = Date.now() + this.wait;
    return EARLY_WAIT_MS;
  }

  private failed(action: AcceptedAction, error: unknown, signal: AbortSignal) {
    this.earlyUntil = 0;
    if (!transientReadFailure(error)) {
      this.unreadable = true;
      this.show(action.cancel ? undefined : 'unreadable');
      this.report(action, 'unreadable');
      return;
    }
    this.show(undefined);
    if (signal.aborted) return;
    this.progress = undefined;
    this.wait = Math.min(this.wait * 2, LONGEST_WAIT_MS);
    this.failures += 1;
    const named = serverDelay(error);
    if (named !== undefined) this.status.holdUntil(Date.now() + named);
    return rateLimitDelay(error, this.wait, this.failures);
  }

  private report(
    { cancel, commandId, responseId, turnSequence }: AcceptedAction,
    result: Extract<StopEvent, { type: 'delivery' }>['result'],
  ) {
    if (!cancel) return;
    const target = { turn: String(turnSequence), responseId };
    const saved = savedStops(this.session?.journal.saved, target, this.owner.messages());
    this.owner.report({ type: 'delivery', target, commandId, result, saved });
  }

  /** Once is enough. After a failure a person decides what happens next. */
  private async find(signal: AbortSignal): Promise<undefined> {
    const { session, unchecked } = this;
    const commands = this.owner.commands();
    if (!session || !unchecked || !commands) return;
    if (this.owner.requesting()) {
      // A person has asked since the lookup became due.
      this.unchecked = undefined;
      return;
    }
    const { body, responseId } = unchecked;
    const target = { turn: String(body.turn_sequence), responseId };
    const end = this.owner.beginCheck(target);
    let named: number | undefined;
    try {
      await commands.findStop(signal);
    } catch (error) {
      if (!signal.aborted && !this.owner.identityChanged(error)) named = serverDelay(error);
    }
    const retryAt = named === undefined ? undefined : Date.now() + named;
    // One that was cut off here is still owed.
    if (!signal.aborted) this.unchecked = undefined;
    end({ saved: savedStops(session.journal.saved, target, this.owner.messages()), retryAt });
  }
}
