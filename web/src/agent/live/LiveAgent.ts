import type { SetStateAction } from 'react';
import type { CmaWebClient } from '../../api/client';
import { agentReadRetryAt } from '../controllerError';
import type { AgentResourceState } from '../controllerTypes';
import { readCooldown, rememberReadCooldown } from '../readCooldown';
import { retainTerminalProjections } from '../transport/terminalTiming';

type Ready = Extract<AgentResourceState, { status: 'ready' }>;
/** `cleared`: a saved Stop belonged to the response, and it was removed. */
type ResponseEnded = (cleared: boolean) => void;

/** One value for one moment. It is the same object until something in it changed. */
export interface LiveAgentSnapshot {
  readonly state: AgentResourceState;
}

/**
 * The state of one open conversation. Transport code reports facts to it, screens read its
 * snapshot, and neither keeps a copy. Creating or reading one has no effect.
 */
export class LiveAgent {
  private held: LiveAgentSnapshot;
  private open?: { readonly responseEnded: ResponseEnded };
  private readonly listeners = new Set<() => void>();

  constructor(
    readonly id: string | undefined,
    initial: AgentResourceState,
    private readonly retain: (agent: LiveAgent, state: AgentResourceState) => void,
  ) {
    this.held = { state: initial };
  }

  readonly snapshot = () => this.held;

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /** Only the open Agent takes updates. It can be opened again later. */
  start(responseEnded: ResponseEnded): () => void {
    const open = { responseEnded };
    this.open = open;
    return () => {
      if (this.open === open) this.open = undefined;
    };
  }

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
    this.publish(next);
  };

  private followResponse(previous: AgentResourceState, { conversation, v2, v2Items }: Ready) {
    const before = previous.status === 'ready' && previous.v2 === v2 ? previous : undefined;
    const closed = conversation.lastClosedResponse;
    if (!v2 || !closed || before?.conversation.lastClosedResponse === closed) return;
    // Clear the saved Stop first, so that the next response starts without it.
    const cleared = v2.journal.settleStop(closed.responseId, closed.turnSequence, v2Items);
    if (cleared || before?.conversation.responseBinding === closed)
      this.open?.responseEnded(cleared);
  }

  private publish(state: AgentResourceState) {
    if (state === this.held.state) return;
    this.held = { state };
    for (const listener of [...this.listeners]) listener();
  }
}

const keptAgents = 6;

/** The last conversations of one account and client. They exist in memory only. */
export class LiveAgents {
  private readonly kept = new Map<string, LiveAgent>();

  constructor(
    private readonly client: CmaWebClient,
    private readonly viewer?: string,
  ) {}

  /** An Agent is kept once its conversation is there, not because it was looked up. */
  find(id: string | undefined): LiveAgent {
    return (
      (id === undefined ? undefined : this.kept.get(id)) ??
      new LiveAgent(id, this.opening(id), this.retain)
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
