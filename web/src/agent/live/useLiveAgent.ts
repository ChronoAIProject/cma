import {
  createContext,
  use,
  useLayoutEffect,
  useReducer,
  useRef,
  useState,
  type RefObject,
} from 'react';
import type { CmaWebClient } from '../../api/client';
import type { AgentResourceState } from '../controllerTypes';
import { noteTerminalUiCommit } from '../transport/terminalTiming';
import { LiveAgents, type LiveAgent, type LiveAgentSnapshot } from './LiveAgent';

export const LiveAgentContext = createContext<LiveAgent | undefined>(undefined);

/** One part of the open conversation. The component renders only when that part changes. */
export function useLiveAgent<T>(select: (snapshot: LiveAgentSnapshot) => T): T {
  const agent = use(LiveAgentContext);
  if (!agent) throw new Error('This view must be inside AgentControllerProvider.');
  return useSelection(agent, select);
}

/**
 * Frames of one network chunk arrive in separate microtasks. `useSyncExternalStore` would
 * render each of them, while an ordinary update renders them together.
 */
function useSelection<T>(agent: LiveAgent, select: (snapshot: LiveAgentSnapshot) => T): T {
  const [, render] = useReducer((count: number) => count + 1, 0);
  const value = select(agent.snapshot());
  const shown = useRef({ select, value });
  useLayoutEffect(() => {
    shown.current = { select, value };
  }, [select, value]);
  useLayoutEffect(() => {
    const check = () => {
      const { select, value } = shown.current;
      if (!Object.is(select(agent.snapshot()), value)) render();
    };
    // Another effect of the same commit can have changed the Agent already.
    check();
    return agent.subscribe(check);
  }, [agent]);
  return value;
}

const whole = (snapshot: LiveAgentSnapshot) => snapshot;

/** Opens the selected Agent and keeps the ones visited before. */
export function useSelectedAgent(
  client: CmaWebClient,
  viewer: string | undefined,
  agentId: string | undefined,
  responseEnded: (cleared: boolean) => void,
) {
  const [selection, select] = useState(() => selectAgent(client, viewer, agentId));
  let { agent } = selection;
  if (selection.client !== client || selection.viewer !== viewer || agent.id !== agentId) {
    const next = selectAgent(client, viewer, agentId, selection);
    agent = next.agent;
    select(next);
  }
  const snapshot = useSelection(agent, whole);
  const { state } = snapshot;
  const current = useRef(agent);
  useLayoutEffect(() => {
    current.current = agent;
    return agent.start(responseEnded);
  }, [agent, responseEnded]);
  useLayoutEffect(() => {
    if (state.status === 'ready') noteTerminalUiCommit(state.conversation);
  }, [state]);
  // Callbacks read the state of the open Agent at the moment they run.
  const [stateRef] = useState<RefObject<AgentResourceState>>(() => ({
    get current() {
      return current.current.snapshot().state;
    },
  }));
  return { agent, ...snapshot, stateRef };
}

function selectAgent(
  client: CmaWebClient,
  viewer: string | undefined,
  agentId: string | undefined,
  previous?: { client: CmaWebClient; viewer?: string; agents: LiveAgents },
) {
  const agents =
    previous?.client === client && previous.viewer === viewer
      ? previous.agents
      : new LiveAgents(client, viewer);
  return { client, viewer, agents, agent: agents.find(agentId) };
}
