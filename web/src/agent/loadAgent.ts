import { ApiError, TransportError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import type { AgentDetail, AgentEvent, SandboxEvent, WorkspaceDetail } from '../api/types';
import type { ConversationState } from './conversation';
import { loadV2Agent } from './transport/load';
import type { AgentV2Session } from './transport/client';
import type { V2AgentEventItem } from '@cma/client';
import { takeOpeningReads } from './transport/openingReads';
import { loadAguiAgent } from './transport/loadAgui';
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
  try {
    const v2 = await client.agentTransport?.openForLoad(agentId, { signal });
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
        opening?.read,
      );
  } finally {
    // Legacy keeps its established fresh open/read path; abandoned v2 reads
    // must never escape that fallback or retain a route's resources.
    opening?.dispose();
  }
  return loadAguiAgent(
    client,
    agentId,
    signal,
    allowIncompleteHistory,
    lineage,
    onInputReady,
    onHistoryProgress,
  );
}
