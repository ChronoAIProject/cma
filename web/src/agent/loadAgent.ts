import { ApiError, TransportError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import type {
  AgentDetail,
  AgentEvent,
  AgentUsage,
  SandboxEvent,
  WorkspaceDetail,
} from '../api/types';
import { mergeTranscriptSnapshot } from './chronology';
import { conversationFromTranscript, foldAgentEvent, type ConversationState } from './conversation';
import { loadV2Agent, readyOpeningPreview } from './transport/load';
import type { AgentV2Session } from './transport/client';
import type { V2AgentEventItem } from '@cma/client';
import { takeOpeningReads } from './transport/openingReads';
import { readAgentProjections } from './transport/projections';
import type { ActivityStatus } from './activityStatus';

export interface ReadyAgent {
  readonly activityStatus?: ActivityStatus;
  readonly v2?: AgentV2Session;
  readonly v2Items?: readonly V2AgentEventItem[];
  readonly detail: AgentDetail;
  readonly workspace: WorkspaceDetail;
  readonly conversation: ConversationState;
  readonly sandboxEvents?: readonly SandboxEvent[];
  readonly historyLoading?: boolean;
  readonly historyUnavailable?: boolean;
  readonly workspaceUnavailable?: boolean;
  readonly historyRetryAt?: number;
  /** A complete transcript provides the durable baseline for background live replay. */
  readonly replayReady?: boolean;
}

/** IDs from the current exact personal access read; projections are still read afresh. */
export interface AgentLoadLineage {
  readonly agentId: string;
  readonly workspaceId: string;
  readonly sandboxId: string;
}

function withUsage(conversation: ConversationState, usage: AgentUsage): ConversationState {
  return { ...conversation, usage };
}

export function transientReadFailure(error: unknown): boolean {
  return (error instanceof ApiError && error.isRetryable) || error instanceof TransportError;
}

export async function loadAgent(
  client: CmaWebClient,
  agentId: string,
  signal: AbortSignal,
  allowIncompleteHistory = false,
  onHistoryProgress?: (ready: ReadyAgent) => void,
  lineage?: AgentLoadLineage,
  onInputReady?: (ready: ReadyAgent) => void,
): Promise<ReadyAgent & { readonly durableEvents: readonly AgentEvent[] }> {
  const opening = takeOpeningReads(client, agentId, signal, lineage);
  let publishedOpening: ReadyAgent | undefined;
  try {
    const v2 = await client.agentTransport?.openForLoad(
      agentId,
      { signal },
      opening && onInputReady
        ? (session) => {
            const prepared = opening.completed();
            if (!prepared) return;
            const preview = readyOpeningPreview(prepared, session);
            if (!preview) return;
            return () => {
              signal.throwIfAborted();
              prepared.assertCurrent();
              session.assertOwner(prepared.owner);
              onInputReady(preview);
              publishedOpening = preview;
            };
          }
        : undefined,
    );
    if (v2 !== undefined)
      return await loadV2Agent(
        client,
        agentId,
        signal,
        v2,
        allowIncompleteHistory,
        onHistoryProgress,
        lineage,
        onInputReady,
        undefined,
        opening,
        publishedOpening,
      );
  } finally {
    // Legacy keeps its established fresh open/read path; abandoned v2 reads
    // must never escape that fallback or retain a route's resources.
    opening?.dispose();
  }
  const {
    hierarchy,
    transcript,
    usage: usageRead,
  } = readAgentProjections(client, agentId, signal, lineage);
  const metadata = hierarchy.then((value) => {
    signal.throwIfAborted();
    onInputReady?.({
      ...value,
      conversation: conversationFromTranscript({ agentId, turns: [], throughSeq: 0 }),
      historyLoading: true,
    });
    return value;
  });
  const projections = Promise.all([metadata, transcript]).then(([value, transcript]) => {
    signal.throwIfAborted();
    const snapshot = conversationFromTranscript(transcript);
    onInputReady?.({
      ...value,
      conversation: snapshot,
      historyLoading: true,
      historyUnavailable: false,
      replayReady: true,
    });
    return { ...value, transcript, snapshot };
  });
  const [{ detail, workspace, transcript: persisted, snapshot }, usage] = await Promise.all([
    projections,
    usageRead,
  ]);
  signal.throwIfAborted();
  let conversation = conversationFromTranscript({ ...persisted, turns: [], throughSeq: 0 });
  const durableEvents: AgentEvent[] = [];
  let cursor = 0;
  let historyUnavailable = false;
  const preview = withUsage(snapshot, usage);
  let previewPublished = onInputReady !== undefined;
  for (;;) {
    let page;
    try {
      page = await client.readAgentEvents(agentId, { cursor, signal });
    } catch (error) {
      if (signal.aborted || !allowIncompleteHistory || !transientReadFailure(error)) throw error;
      historyUnavailable = true;
      break;
    }
    signal.throwIfAborted();
    durableEvents.push(...page.items);
    conversation = page.items.reduce(foldAgentEvent, conversation);
    if (page.next === undefined) break;
    if (page.next <= cursor) throw new Error('Agent event pagination did not advance.');
    cursor = page.next;
    // Publish the transcript once so older tool calls never appear newly active.
    if (!previewPublished) {
      onHistoryProgress?.({
        detail,
        workspace,
        conversation: preview,
        historyLoading: true,
        historyUnavailable: false,
      });
      previewPublished = true;
    }
  }
  conversation = historyUnavailable
    ? preview
    : mergeTranscriptSnapshot(conversation, snapshot, conversation.cursor, true);
  if (!historyUnavailable && usage.throughSeq >= (conversation.usage?.throughSeq ?? 0))
    conversation = withUsage(conversation, usage);

  return {
    detail,
    workspace,
    conversation,
    durableEvents,
    historyLoading: false,
    historyUnavailable,
    replayReady: true,
  };
}
