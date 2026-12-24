import type { SetStateAction } from 'react';
import type { CmaWebClient } from '../../api/client';
import type { ReadRuntime } from '../../data/readRuntime';
import { agentReadRetryAt } from '../controllerError';
import type { AgentDetail } from '../../api/types';
import type { AgentResourceState } from '../controllerTypes';
import { readCooldown, rememberReadCooldown } from '../readCooldown';
import type { ConversationState } from '../model';
import { connect } from '../transport/connect';
import { retainTerminalProjections } from '../transport/terminalTiming';
import type { StreamState } from './following';
import { Reading, type Access, type Connect } from './reading';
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
  type StopState,
  type StopTarget,
} from './stop';

type Ready = Extract<AgentResourceState, { status: 'ready' }>;
type AgentStatus = AgentDetail['status'];

export interface StreamView {
  readonly state: StreamState;
  /** Why it ended, if the server refused it. */
  readonly refusal?: unknown;
}

/** What was read in this visit about an Agent that is being prepared. */
export interface PreparationView {
  /** The begin of the last read that the server answered, and the page's number for the account. */
  readonly read?: { readonly startedAt: number; readonly epoch: number };
  /** The last step that was read completely. Every step is a new object. */
  readonly step?: { readonly status: AgentStatus };
  /** Why the last step could not be read. */
  readonly failure?: unknown;
}

/** One value for one moment. It is the same object until something in it changed. */
export interface LiveAgentSnapshot {
  readonly state: AgentResourceState;
  readonly stop: StopState;
  readonly stream: StreamView;
  /**
   * Grows each time a lost stream is accepted again or the conversation was read again. The queue
   * reads itself then.
   */
  readonly reconnects: number;
  /**
   * Grows each time the conversation was read from nothing on request. Whatever is still open in
   * it, a Stop or a message without an answer, is asked for again then.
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
}

/**
 * The state of one open conversation. Transport code reports facts to it, screens read its
 * snapshot, and neither keeps a copy. Creating or reading one has no effect.
 */
export class LiveAgent {
  private held: LiveAgentSnapshot;
  private facts: Stop = noStop;
  private request?: { readonly event: StopEvent; readonly responseEnded?: () => void };
  private delivery?: StopEvent;
  private open = false;
  private overdueAt?: number;
  private timer?: ReturnType<typeof setTimeout>;
  private readonly listeners = new Set<() => void>();
  private readonly reading?: Reading;

  constructor(
    readonly id: string | undefined,
    initial: AgentResourceState,
    private readonly retain: (agent: LiveAgent, state: AgentResourceState) => void,
    connect: Connect,
  ) {
    this.held = {
      state: initial,
      stop: stopState(this.facts),
      stream: { state: 'off' },
      reconnects: 0,
      renewals: 0,
      preparation: {},
    };
    if (id === undefined) return;
    this.reading = new Reading(id, connect, {
      state: () => this.held.state,
      update: this.update,
      stream: (state, refusal) => this.publish({ stream: { state, refusal } }),
      reconnected: () => this.publish({ reconnects: this.held.reconnects + 1 }),
      renewed: () => this.publish({ renewals: this.held.renewals + 1 }),
      resumed: (resumedAt) => this.publish({ resumedAt }),
      preparationBegan: () => this.publish({ preparation: {} }),
      preparationRead: (startedAt, epoch, news) => {
        const { failure, ...preparation } = this.held.preparation;
        // What is new is read completely now, and only that takes the failure back.
        this.publish({
          preparation: { ...preparation, read: { startedAt, epoch }, ...(news && { failure }) },
        });
      },
      preparationStep: (status) =>
        this.publish({
          preparation: { ...this.held.preparation, step: { status }, failure: undefined },
        }),
      preparationFailed: (failure) =>
        this.publish({ preparation: { ...this.held.preparation, failure } }),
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
      this.publish({ preparation: {} });
      this.open = false;
      this.watchTime();
    };
  }

  /** Reading needs the access that the page has confirmed. Without it everything pauses. */
  permit(access: Access | undefined) {
    if (this.open) this.reading?.permit(access);
  }

  /** Reads the conversation from nothing. What is on the screen stays until there is new text. */
  readonly reload = () => this.reading?.reload();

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

  /** A command was accepted that ends in the stream, so a lost stream connects at once. */
  readonly hurryStream = () => this.reading?.hurryStream();

  /** Absent unless the answer to a message carries its events. The stream pauses until `end`. */
  readonly answer = () => this.reading?.answer();

  /** Whether this error says that another account has answered. Then nothing is shown any more. */
  readonly identityChanged = (error: unknown) => this.reading?.identityChanged(error) ?? false;

  readonly update = (change: SetStateAction<AgentResourceState>) => {
    if (!this.open) return;
    const previous = this.held.state;
    const next = typeof change === 'function' ? change(previous) : change;
    if (next.status === 'ready') {
      if (next.detail.id === this.id) this.followResponse(previous, next);
      if (previous.status === 'ready')
        retainTerminalProjections(previous.conversation, next.conversation);
    }
    this.retain(this, next);
    this.publish({ state: next });
    this.reading?.changed();
  };

  /** The running response, if it is known. A reload does not end it. */
  get running(): StopTarget | undefined {
    return this.facts.target;
  }

  /** Accepted commands that are known not to have reached the running response. */
  get undelivered(): readonly string[] {
    return this.facts.undelivered;
  }

  readonly report = (event: StopEvent) => {
    if (event.type === 'delivery') this.delivery = event;
    this.change(event);
    this.publish({});
  };

  /**
   * Asks for one request about Stop. Without an answer it must not be sent, because a Stop is on
   * its way. The returned function reports the end of the request. It does nothing after a newer
   * request started, or after the response ended.
   */
  requestStop(
    event: Extract<StopEvent, { type: 'pressed' | 'continued' }>,
    responseEnded?: () => void,
  ): ((end: StopEnd) => void) | undefined {
    if (!mayRequestStop(this.facts, event)) return undefined;
    const request = { event, responseEnded };
    this.request = request;
    this.report(event);
    return (end) => {
      if (this.request !== request) return;
      this.request = undefined;
      this.report({ type: 'settled', target: event.target, ...end });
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

  private change(event: StopEvent) {
    this.facts = changeStop(this.facts, event, performance.now());
  }

  private publish(change: Partial<LiveAgentSnapshot>) {
    this.watchTime();
    const next = { ...this.held, ...change, stop: stopState(this.facts) };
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
      new LiveAgent(id, this.opening(id), this.retain, (signal, place) =>
        connect(this.client, this.runtime, id!, signal, { user: this.viewer, place }),
      )
    );
  }

  private opening(id: string | undefined): AgentResourceState {
    if (id === undefined) return { status: 'idle' };
    const retryAt = readCooldown(this.client, this.viewer, id);
    return retryAt > Date.now()
      ? { status: 'error', message: 'Agent is busy. Retrying automatically.', retryAt }
      : { status: 'loading' };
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
