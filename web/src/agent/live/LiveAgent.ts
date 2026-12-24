import type { SetStateAction } from 'react';
import type { CmaWebClient } from '../../api/client';
import type { ReadRuntime } from '../../data/readRuntime';
import { readSandboxHistory } from '../../sandbox/eventHistory';
import { agentReadRetryAt } from '../controllerError';
import type { AgentResourceState } from '../controllerTypes';
import { readCooldown, rememberReadCooldown } from '../readCooldown';
import type { ConversationState } from '../model';
import { connect } from '../transport/connect';
import { stopHindrance } from '../controlReadiness';
import { retainTerminalProjections } from '../transport/terminalTiming';
import { ActionWatch, type ActionProblem } from './actionWatch';
import type { StreamState } from './following';
import type { Input, InputBlock, InputMessage } from './input';
import { notPrepared, type PreparationView, type ReadSandboxEvents } from './preparation';
import { Reading, type Access, type Connect } from './reading';
import { unopened, type Ready } from './readyState';
import { savedStops, stopTarget } from './savedStop';
import {
  changeStop,
  mayRequestStop,
  noStop,
  sameResponse,
  STOP_OVERDUE_MS,
  stopState,
  type SavedStop,
  type Stop,
  type StopEvent,
  type StopRefusal,
  type StopState,
  type StopTarget,
} from './stop';
import { Writing, type WritingPage } from './writing';

export interface StreamView {
  readonly state: StreamState;
  /** Why it ended, if the server refused it. */
  readonly refusal?: unknown;
}

/** One value for one moment. It is the same object until something in it changed. */
export interface LiveAgentSnapshot {
  readonly state: AgentResourceState;
  readonly stop: StopState;
  /** What a person has to know about the last accepted action, beside the state of Stop. */
  readonly actionProblem?: ActionProblem;
  readonly stream: StreamView;
  /**
   * Grows each time a lost stream is accepted again or the conversation was read again. The queue
   * reads itself then.
   */
  readonly reconnects: number;
  /**
   * Grows each time the conversation was read from nothing on request. A message without an
   * answer is asked for again then.
   */
  readonly renewals: number;
  /** When the paused Sandbox went on, if the stream has said so. */
  readonly resumedAt?: string;
  readonly preparation: PreparationView;
  /** The messages of this tab and those that wait. Nothing can be sent before a page has opened. */
  readonly input: Input;
  /** The list of the messages that wait may be out of date. */
  readonly listUnreadable: boolean;
}

/** What is known when a request about Stop ends. */
export interface StopEnd {
  readonly saved?: readonly SavedStop[];
  /** The time the server named, if it did. */
  readonly retryAt?: number;
  /** Nothing was sent, because the server would not stop this response. */
  readonly refused?: StopRefusal;
}

interface RequestUnderWay {
  readonly event: Extract<StopEvent, { type: 'pressed' | 'continued' }>;
  readonly responseEnded?: () => void;
  /** The page asks by itself what became of a saved Stop. */
  readonly automatic?: boolean;
}

/**
 * The state of one open conversation. Transport code reports facts to it, screens read its
 * snapshot, and neither keeps a copy. Creating or reading one has no effect.
 */
export class LiveAgent {
  private held: LiveAgentSnapshot;
  private facts: Stop = noStop;
  private request?: RequestUnderWay;
  private delivery?: StopEvent;
  private open = false;
  /** The page has taken its access away. */
  private suspended = false;
  /** The page has taken its access away and has not confirmed it again. */
  private away = false;
  private overdueAt?: number;
  private timer?: ReturnType<typeof setTimeout>;
  private readonly listeners = new Set<() => void>();
  private readonly reading?: Reading;
  private readonly actions?: ActionWatch;
  private readonly writing: Writing;
  /** Ends the Stop of a message that is on its way. */
  private interrupting?: { readonly target: StopTarget; readonly end?: (end: StopEnd) => void };
  /** The number of the last account for which the actions were asked for. */
  private epoch?: number;

  constructor(
    readonly id: string | undefined,
    initial: AgentResourceState,
    private readonly retain: (agent: LiveAgent, state: AgentResourceState) => void,
    connect: Connect,
    readSandboxEvents: ReadSandboxEvents,
  ) {
    this.writing = new Writing(id ?? '', {
      state: () => this.held.state,
      answer: () => this.reading?.answer(),
      catchUp: (signal) => this.catchUp(signal),
      stopping: () => {
        const { request } = this.facts;
        return request.phase === 'sending' && !request.withMessage;
      },
      changed: () => this.messagesChanged(),
      identityChanged: (error) => this.identityChanged(error),
    });
    this.held = {
      state: initial,
      stop: stopState(this.facts),
      stream: { state: 'off' },
      reconnects: 0,
      renewals: 0,
      preparation: notPrepared,
      input: this.writing.input,
      listUnreadable: false,
    };
    if (id === undefined) return;
    this.reading = new Reading(id, connect, readSandboxEvents, {
      state: () => this.held.state,
      update: this.update,
      stream: (state, refusal) => this.publish({ stream: { state, refusal } }),
      reconnected: () => {
        this.publish({ reconnects: this.held.reconnects + 1 });
        this.writing.refreshList();
      },
      resumed: (resumedAt) => this.publish({ resumedAt }),
      preparation: (preparation) => this.publish({ preparation }),
      connected: (connected) => this.writing.connect(connected),
    });
    this.actions = new ActionWatch({
      state: () => this.held.state,
      commands: () => this.reading?.commands,
      messages: () => this.writing.input.messages,
      running: () => this.running,
      undelivered: () => this.facts.undelivered,
      requesting: () => this.request !== undefined && !this.request.automatic,
      report: this.report,
      beginCheck: (target) =>
        this.beginRequest({
          event: { type: 'continued', target, action: 'check' },
          automatic: true,
        }),
      hurryStream: (ended) => this.reading?.hurryStream(ended),
      changed: () => this.publish({}),
      identityChanged: this.identityChanged,
    });
  }

  readonly snapshot = () => this.held;

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /** Only the open Agent takes updates. It can be opened again later. */
  start(): () => void {
    this.open = true;
    this.watchTime();
    return () => {
      this.reading?.close();
      this.actions?.close();
      this.writing.permit(undefined);
      this.open = false;
      this.watchTime();
    };
  }

  /** Reading needs the access that the page has confirmed. Without it everything pauses. */
  permit(access: Access | undefined) {
    if (!this.open) return;
    this.suspended = access === undefined;
    if (this.suspended) this.away = true;
    this.checkReading(this.held.state);
    this.publish({});
    this.reading?.permit(access?.hidden ? undefined : access);
    this.writing.permit(access);
    if (!access || access.hidden || access.checking) {
      this.actions?.permit(false);
      return;
    }
    // Losing access has cut off a request that was on its way. The server may have it.
    if (this.away) this.actions?.lookAgain();
    this.away = false;
    // With other rights the answer can be another one.
    this.actions?.changed(access.epoch !== this.epoch);
    this.epoch = access.epoch;
    this.actions?.permit(true);
  }

  /** Reads the conversation from nothing. What is on the screen stays until there is new text. */
  readonly reload = () => this.reading?.reload() ?? false;

  /** A restart was accepted. Nobody can ask for another one before the new details are here. */
  readonly restarted = () => this.reading?.restarted();

  readonly refreshDetails = () => this.reading?.refreshDetails();

  /**
   * Reads what was recorded up to now. Fails if that does not reach the present end, or if the
   * history is not complete.
   */
  async catchUp(signal: AbortSignal): Promise<void> {
    if (!this.reading) throw new Error('No Agent is open.');
    await this.reading.catchUp(signal);
  }

  /** A request of this tab has ended. If the server accepted it, its result is followed. */
  readonly requestEnded = () => {
    if (this.open) this.actions?.changed();
  };

  /** A page has opened where a person can write. Gives what closes it. */
  readonly write = (page: WritingPage) => this.writing.open(page);

  /** Absent before such a page and the conversation are there. */
  get messages() {
    return this.writing.messages;
  }

  /** Why the page can take no message now, if it cannot. */
  readonly block = (blocked: InputBlock | undefined) => this.writing.block(blocked);

  /** For a person who does not trust the list of what waits. */
  readonly readListAgain = () => this.writing.readListAgain();

  /**
   * What a message has to ask for now to interrupt the running response. Absent if there is none,
   * or if this protocol cannot do it.
   */
  readonly interruption = () => {
    const { turn, responseId } = this.running ?? {};
    if (turn === undefined || responseId === undefined) return;
    return this.writing.interruption?.({ responseId, turn: Number(turn) });
  };

  /** Absent unless the answer to a message carries its events. The stream pauses until `end`. */
  readonly answer = () => this.reading?.answer();

  /** Whether this error says that another account has answered. Then nothing is shown any more. */
  readonly identityChanged = (error: unknown) => this.reading?.identityChanged(error) ?? false;

  readonly update = (change: SetStateAction<AgentResourceState>, renewed = false) => {
    if (!this.open) return;
    const previous = this.held.state;
    const next = typeof change === 'function' ? change(previous) : change;
    if (next.status === 'ready') {
      if (next.detail.id === this.id) this.followResponse(previous, next);
      if (previous.status === 'ready')
        retainTerminalProjections(previous.conversation, next.conversation);
    }
    if (renewed) this.change({ type: 'renewed' });
    this.checkReading(next);
    this.retain(this, next);
    const { renewals } = this.held;
    this.publish({ state: next, renewals: renewed ? renewals + 1 : renewals });
    this.actions?.changed(renewed);
    this.reading?.changed();
    this.writing.changed();
  };

  /** The running response, if it is known. A reload does not end it. */
  get running(): StopTarget | undefined {
    return this.facts.target;
  }

  readonly report = (event: StopEvent) => {
    if (event.type === 'delivery') this.delivery = event;
    this.change(event);
    this.publish({});
    this.writing.showBlock();
    // It can end a request, or make another one the current Stop.
    if (this.open) this.actions?.changed();
  };

  /**
   * A person asks for one request about Stop. Without an answer it must not be sent: Stop is on
   * its way or not possible, or the server wants to be left alone. The returned function reports
   * the end of the request. It does nothing after a newer request started, or after the response
   * ended.
   */
  requestStop(
    event: Extract<StopEvent, { type: 'pressed' | 'continued' }>,
    responseEnded?: () => void,
  ): ((end: StopEnd) => void) | undefined {
    return this.open && mayRequestStop(this.facts, event, Date.now())
      ? this.beginRequest({ event, responseEnded })
      : undefined;
  }

  private beginRequest(request: RequestUnderWay) {
    this.request = request;
    this.report(request.event);
    return (end: StopEnd) => {
      // The server wants to be left alone, also if nobody waits for this answer any more.
      if (end.retryAt !== undefined) this.actions?.holdLookup(end.retryAt);
      if (this.request !== request) return;
      this.request = undefined;
      this.report({ type: 'settled', target: request.event.target, ...end });
      // The conversation does not know yet that its response has ended.
      if (end.refused === 'inactive') this.reading?.hurryStream();
    };
  }

  private followResponse(previous: AgentResourceState, next: Ready) {
    const { conversation, v2, v2Items } = next;
    const before = previous.status === 'ready' && previous.v2 === v2 ? previous : undefined;
    const closed = conversation.lastClosedResponse;
    if (v2 && closed && before?.conversation.lastClosedResponse !== closed) {
      // Clear the saved Stop first, so that the next response starts without it.
      const settled = v2.journal.settleStop(closed.responseId, closed.turnSequence, v2Items);
      if (settled || before?.conversation.responseBinding === closed) {
        const { responseEnded } = this.request ?? {};
        this.request = undefined;
        responseEnded?.();
      }
    }
    const target = stopTarget(conversation);
    const known = this.facts.target;
    // Loading shows part of the history first, which does not say yet that nothing is running.
    if (!target && (next.historyLoading || next.historyUnavailable) && !isClosed(known, closed))
      return;
    this.change({ type: 'response', target });
    if (
      !target ||
      (before && sameResponse(known, target) && known?.responseId === target.responseId)
    )
      return;
    this.change({ type: 'restored', target, saved: this.savedStops(target, v2) });
    // These can arrive before the conversation says which response is running.
    if (this.request) this.change(this.request.event);
    if (this.delivery) this.change(this.delivery);
  }

  /** Every request to stop this response that the tab knows, also one that came with a message. */
  readonly savedStops = (target: StopTarget, session = this.session) =>
    savedStops(session?.journal.saved, target, this.writing.input.messages);

  private get session() {
    const { state } = this.held;
    return state.status === 'ready' ? state.v2 : undefined;
  }

  private messagesChanged() {
    this.followInterruption();
    this.publish({});
    if (this.open) this.actions?.changed();
  }

  /** A message that interrupts is the Stop of its response as long as it is on its way. */
  private followInterruption() {
    const { request } = this.writing.input.messages.find(isInterrupting) ?? {};
    if (request?.kind === 'interrupt') {
      if (this.interrupting) return;
      const target = { responseId: request.responseId, turn: String(request.turn) };
      const end = this.requestStop({ type: 'pressed', target, withMessage: true });
      this.interrupting = { target, end };
    } else if (this.interrupting) {
      const { target, end } = this.interrupting;
      this.interrupting = undefined;
      end?.({ saved: this.savedStops(target) });
    }
  }

  /** Access and the reading of the conversation decide what Stop can offer. */
  private checkReading(state: AgentResourceState) {
    this.change({ type: 'availability', reason: stopHindrance(state, this.id, this.suspended) });
    this.change({ type: 'rereading', active: this.reading?.rereading ?? false });
  }

  private change(event: StopEvent) {
    this.facts = changeStop(this.facts, event, performance.now());
  }

  private publish(change: Partial<LiveAgentSnapshot>) {
    this.watchTime();
    const next = {
      ...this.held,
      ...change,
      stop: stopState(this.facts),
      actionProblem: this.actions?.problem,
      input: this.writing.input,
      listUnreadable: this.writing.listUnreadable,
    };
    if (sameSnapshot(this.held, next)) return;
    this.held = next;
    for (const listener of [...this.listeners]) listener();
  }

  /** The only clock of Stop. It runs while an accepted request waits for the response to end. */
  private watchTime() {
    const { request } = this.facts;
    const due =
      this.open && request.phase === 'stopping' && !request.overdue && !request.withMessage
        ? request.since + STOP_OVERDUE_MS
        : undefined;
    if (due === this.overdueAt) return;
    clearTimeout(this.timer);
    this.overdueAt = due;
    if (due === undefined) return;
    this.timer = setTimeout(
      () => {
        this.overdueAt = undefined;
        this.report({ type: 'time' });
      },
      Math.max(0, due - performance.now()),
    );
  }
}

const isInterrupting = ({ request, delivery }: InputMessage) =>
  request?.kind === 'interrupt' && delivery.phase === 'sending';

function isClosed(
  known: StopTarget | undefined,
  closed: ConversationState['lastClosedResponse'],
): boolean {
  return (
    closed !== undefined &&
    sameResponse(known, { turn: String(closed.turnSequence), responseId: closed.responseId })
  );
}

function sameSnapshot(left: LiveAgentSnapshot, right: LiveAgentSnapshot) {
  const keys = Object.keys(right) as (keyof LiveAgentSnapshot)[];
  return keys.every((key) => left[key] === right[key]);
}

const keptAgents = 6;

/** The last conversations of one account and client. They exist in memory only. */
export class LiveAgents {
  private readonly kept = new Map<string, LiveAgent>();

  constructor(
    private readonly client: CmaWebClient,
    private readonly runtime: ReadRuntime,
    private readonly viewer?: string,
  ) {}

  /** An Agent is kept once its conversation is there, not because it was looked up. */
  find(id: string | undefined): LiveAgent {
    return (
      (id === undefined ? undefined : this.kept.get(id)) ??
      new LiveAgent(
        id,
        this.opening(id),
        this.retain,
        (signal, place) =>
          connect(this.client, this.runtime, id!, signal, { user: this.viewer, place }),
        (sandboxId, signal, known) => readSandboxHistory(this.client, sandboxId, signal, known),
      )
    );
  }

  private opening(id: string | undefined): AgentResourceState {
    if (id === undefined) return { status: 'idle' };
    return unopened(readCooldown(this.client, this.viewer, id));
  }

  private readonly retain = (agent: LiveAgent, state: AgentResourceState) => {
    const { id } = agent;
    if (id === undefined) return;
    rememberReadCooldown(this.client, this.viewer, id, agentReadRetryAt(state));
    this.kept.delete(id);
    if (state.status !== 'ready' || state.detail.id !== id) return;
    this.kept.set(id, agent);
    if (this.kept.size > keptAgents) this.kept.delete(this.kept.keys().next().value!);
  };
}
