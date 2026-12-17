import { useCallback, useLayoutEffect, useRef, useState, type SetStateAction } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AgentResourceState } from './controllerTypes';
import { readCooldown, rememberReadCooldown } from './readCooldown';
import { agentReadRetryAt } from './controllerError';
import type { AgentLoadLineage } from './loadAgent';
import { noteTerminalUiCommit, retainTerminalProjections } from './transport/terminalTiming';

const loading: AgentResourceState = { status: 'loading' };

/** Bounded, memory-only views belong to one mounted account and API client. */
class AgentViews {
  constructor(
    private readonly client: CmaWebClient,
    private readonly viewer?: string,
  ) {}
  private readonly values = new Map<string, AgentResourceState>();
  get(id: string | undefined): AgentResourceState {
    if (id === undefined) return { status: 'idle' };
    const retryAt = readCooldown(this.client, this.viewer, id);
    return (
      this.values.get(id) ??
      (retryAt > Date.now()
        ? { status: 'error', message: 'Agent is busy. Retrying automatically.', retryAt }
        : { status: 'loading' })
    );
  }
  put(id: string | undefined, value: AgentResourceState) {
    if (id === undefined) return;
    rememberReadCooldown(this.client, this.viewer, id, agentReadRetryAt(value));
    this.values.delete(id);
    if (value.status !== 'ready' || value.detail.id !== id) return;
    this.values.set(id, value);
    if (this.values.size > 6) this.values.delete(this.values.keys().next().value!);
  }
}

export function useRetainedAgentState(
  client: CmaWebClient,
  viewer: string | undefined,
  agent: string | undefined,
  onSettledStop: (retired: boolean) => void,
  authEpoch: number | undefined,
  lineage: AgentLoadLineage | undefined,
) {
  const [scope, setScope] = useState(() => ({
    client,
    viewer,
    authEpoch,
    views: new AgentViews(client, viewer),
  }));
  let views = scope.views;
  if (scope.client !== client || scope.viewer !== viewer || scope.authEpoch !== authEpoch) {
    views = new AgentViews(client, viewer);
    setScope({ client, viewer, authEpoch, views });
  }
  const [rendered, render] = useState(() => ({ views, agent, value: views.get(agent) }));
  const selected =
    rendered.views === views && rendered.agent === agent ? rendered.value : views.get(agent);
  const state =
    selected.status === 'ready' &&
    lineage !== undefined &&
    (selected.detail.sandbox.id !== lineage.sandboxId ||
      selected.workspace.id !== lineage.workspaceId)
      ? loading
      : selected;
  const current = useRef(state);
  const active = useRef({ views, agent });
  useLayoutEffect(() => {
    active.current = { views, agent };
    current.current = state;
    if (state.status === 'ready') noteTerminalUiCommit(state.conversation);
  }, [views, agent, state]);
  const setState = useCallback(
    (update: SetStateAction<AgentResourceState>) => {
      if (active.current.views !== views || active.current.agent !== agent) return;
      const previous = current.current;
      const next = typeof update === 'function' ? update(previous) : update;
      if (next.status === 'ready' && next.v2 && next.detail.id === agent) {
        const closed = next.conversation.lastClosedResponse;
        if (
          closed &&
          (previous.status !== 'ready' ||
            previous.v2 !== next.v2 ||
            previous.conversation.lastClosedResponse !== closed)
        ) {
          // Clear the old Stop before publishing the terminal turn and enabling its successor.
          const retired = next.v2.journal.settleStop(
            closed.responseId,
            closed.turnSequence,
            next.v2Items,
          );
          const wasActive =
            previous.status === 'ready' &&
            previous.v2 === next.v2 &&
            previous.conversation.responseBinding === closed;
          if (retired || wasActive) onSettledStop(retired);
        }
      }
      if (previous.status === 'ready' && next.status === 'ready')
        retainTerminalProjections(previous.conversation, next.conversation);
      current.current = next;
      views.put(agent, next);
      render({ views, agent, value: next });
    },
    [views, agent, onSettledStop],
  );
  return [state, setState, current] as const;
}
