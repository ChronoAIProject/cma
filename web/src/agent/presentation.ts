import { UNTITLED_TASK } from '../vocabulary/taskTitle';
import type { AgentResourceState } from './controllerTypes';
import { useMemo } from 'react';
import type { AgentDetail, AgentStatus, AgentSummary } from '../api/types';
import { observedActivity } from './activityStatus';
import type { ConversationState } from './conversation';
import { currentAgentStatus } from './status';
import { mergeRuntimeMetadata } from './runtimeMetadata';

export function usePresentedAgent(
  state: AgentResourceState,
  summary?: AgentSummary,
): AgentResourceState {
  const ready = state.status === 'ready' ? state : undefined;
  const saved = ready?.detail;
  const { ownerTitle, title, runtimeMetadata } = ready?.conversation ?? {};
  const status = ready && currentAgentStatus(ready.detail, ready.conversation, summary);
  // Streamed text changes the conversation, so derive the detail from its own inputs.
  const detail = useMemo(
    () => saved && presentDetail(saved, { ownerTitle, title, runtimeMetadata }, status),
    [saved, ownerTitle, title, runtimeMetadata, status],
  );
  return useMemo(() => withPresentation(state, detail, summary), [state, detail, summary]);
}

/** The same label is used by the header, document title and hierarchy. */
export function agentDisplayTitle(
  agent: Pick<AgentDetail, 'title' | 'ownerTitle' | 'runtimeMetadata'> & { readonly id?: string },
): string {
  const metadata = agent.runtimeMetadata;
  const ownerTitle = agent.ownerTitle?.trim();
  if (ownerTitle) return ownerTitle;
  const providerTitle =
    metadata?.descriptionSource === 'provider_title' ? metadata.description : undefined;
  for (const candidate of [agent.title, providerTitle]) {
    const title = boundedTitle(candidate);
    if (
      title &&
      title !== 'Untitled agent' &&
      title !== UNTITLED_TASK &&
      title !== agent.id &&
      title !== `Agent ${agent.id}`
    ) {
      return title;
    }
  }
  return UNTITLED_TASK;
}

function boundedTitle(value: string | undefined): string | undefined {
  return value === undefined
    ? undefined
    : Array.from(value.trim().split(/[\r\n]/, 1)[0] ?? '')
        .filter((character) => !/\p{Cc}/u.test(character))
        .slice(0, 64)
        .join('')
        .trim();
}

/** Runtime notifications update visible metadata without a hierarchy refresh. */
export function presentAgent(
  state: AgentResourceState,
  status?: AgentStatus,
  summary?: AgentSummary,
): AgentResourceState {
  return state.status === 'ready'
    ? withPresentation(state, presentDetail(state.detail, state.conversation, status), summary)
    : state;
}

function presentDetail(
  saved: AgentDetail,
  live: Pick<ConversationState, 'ownerTitle' | 'title' | 'runtimeMetadata'>,
  status: AgentStatus = saved.status,
): AgentDetail {
  const ownerTitle = live.ownerTitle ?? saved.ownerTitle;
  const title = live.title ?? saved.title;
  const runtimeMetadata = mergeRuntimeMetadata(saved.runtimeMetadata, live.runtimeMetadata);
  return status === saved.status &&
    runtimeMetadata === saved.runtimeMetadata &&
    ownerTitle === saved.ownerTitle &&
    title === saved.title
    ? saved
    : { ...saved, status, runtimeMetadata, ownerTitle, title };
}

function withPresentation(
  state: AgentResourceState,
  detail: AgentDetail | undefined,
  summary?: AgentSummary,
): AgentResourceState {
  if (state.status !== 'ready' || !detail) return state;
  const activityStatus = observedActivity(state, summary);
  return detail === state.detail && activityStatus === state.activityStatus
    ? state
    : { ...state, activityStatus, detail };
}
