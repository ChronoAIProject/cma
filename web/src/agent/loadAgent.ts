import { ApiError, TransportError } from '@cma/client';
import type { AgentDetail, SandboxEvent, WorkspaceDetail } from '../api/types';
import type { ConversationState } from './conversation';
import type { AgentV2Session } from './transport/client';
import type { V2AgentEventItem } from '@cma/client';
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
