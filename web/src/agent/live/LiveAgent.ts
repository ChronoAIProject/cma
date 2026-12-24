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
import { LONGEST_TIMER_MS } from './dueRead';
import type { StreamState } from './following';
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
  type StopRequest,
  type StopState,
  type StopTarget,
} from './stop';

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
  /** The request that the timer belongs to. */
  private timed?: StopRequest;
  private timer?: ReturnType<typeof setTimeout>;
  private readonly listeners = new Set<() => void>();
  private readonly reading?: Reading;
  private readonly actions?: ActionWatch;
  /** The number of the last account for which the actions were asked for. */
  private epoch?: number;

  constructor(
    readonly id: string | undefined,
    initial: AgentResourceState,
    private readonly retain: (agent: LiveAgent, state: AgentResourceState) => void,
    connect: Connect,
    readSandboxEvents: ReadSandboxEvents,
  ) {
    this.held = {
      state: initial,
      stop: stopState(this.facts),
      stream: { state: 'off' },
      reconnects: 0,
      renewals: 0,
      preparation: notPrepared,
    };
    if (id === undefined) return;
    this.reading = new Reading(id, connect, readSandboxEvents, {
      state: () => this.held.state,
      update: this.update,
      stream: (state, refusal) => this.publish({ stream: { state, refusal } }),
      reconnected: () => this.publish({ reconnects: this.held.reconnects + 1 }),
      resumed: (resumedAt) => this.publish({ resumedAt }),
      preparation: (preparation) => this.publish({ preparation }),
    });
    this.actions = new ActionWatch({
      state: () => this.held.state,
      commands: () => this.reading?.commands,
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
  };

  /** The running response, if it is known. A reload does not end it. */
  get running(): StopTarget | undefined {
    return this.facts.target;
  }

  readonly report = (event: StopEvent) => {
    if (event.type === 'delivery') this.delivery = event;
    this.change(event);
    this.publish({});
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
    return this.open && mayRequestStop(this.facts, event)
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
      if (end.refused !== 'inactive') return;
      if (this.held.stream.state === 'lost') this.reading?.hurryStream();
      else this.reading?.renewStream();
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
    this.change({ type: 'restored', target, saved: savedStops(v2?.journal.saved, target) });
    // These can arrive before the conversation says which response is running.
    if (this.request) this.change(this.request.event);
    if (this.delivery) this.change(this.delivery);
  }

  /** Access and the reading of the conversation decide what Stop can offer. */
  private checkReading(state: AgentResourceState) {
    this.change({ type: 'availability', reason: stopHindrance(state, this.id, this.suspended) });
    this.change({ type: 'rereading', active: this.reading?.rereading ?? false });
  }

  private change(event: StopEvent) {
    const now = performance.now();
    const facts = changeStop(this.facts, event, now);
    // What is saved can name a time that is already over.
    this.facts = changeStop(facts, { type: 'time', at: Date.now() }, now);
  }

  private publish(change: Partial<LiveAgentSnapshot>) {
    this.watchTime();
    const next = {
      ...this.held,
      ...change,
      stop: stopState(this.facts),
      actionProblem: this.actions?.problem,
    };
    if (sameSnapshot(this.held, next)) return;
    this.held = next;
    for (const listener of [...this.listeners]) listener();
  }

  /**
   * The only clock of Stop. It runs while an accepted request waits for the response to end, and
   * until the time that the server has named for the next request.
   */
  private watchTime() {
    const { request } = this.facts;
    if (this.timed === (this.open ? request : undefined)) return;
    clearTimeout(this.timer);
    this.timed = this.open ? request : undefined;
    const left = this.open ? timeLeft(request) : undefined;
    if (left === undefined) return;
    this.timer = setTimeout(
      () => {
        this.timed = undefined;
        this.report({ type: 'time', at: Date.now() });
      },
      Math.min(Math.max(0, left), LONGEST_TIMER_MS),
    );
  }
}

/** How long this request stays as it is if nothing but time passes. */
function timeLeft(request: StopRequest): number | undefined {
  if (request.phase === 'needs_recovery' && request.waiting)
    return (request.retryAt ?? 0) - Date.now();
  if (request.phase === 'stopping' && !request.overdue && !request.withMessage)
    return request.since + STOP_OVERDUE_MS - performance.now();
}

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
