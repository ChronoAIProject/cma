import type { CmaWebClient } from '../api/client';
import type { AgentDetail, SandboxDetail } from '../api/types';
import { useResourceQuery } from '../data/resourceQuery';
import type { SelectedRetiredAgent } from '../useDeletionNoticeReconciliation';

export function useConfirmedRetirement(
  client: CmaWebClient,
  candidate: SelectedRetiredAgent | undefined,
) {
  const sandboxId = candidate?.detail.sandbox.id;
  const viewerId = candidate?.viewerId;
  const observation = useResourceQuery(client, {
    retainStale: true,
    key: [
      'retirement-confirmation',
      viewerId ?? null,
      candidate?.authEpoch ?? null,
      sandboxId ?? null,
    ],
    read:
      sandboxId === undefined
        ? undefined
        : async (signal) => {
            const sandbox = await client.readSandbox(sandboxId, { signal });
            if (sandbox.id !== sandboxId || sandbox.owner !== viewerId)
              throw new Error('The parent Sandbox could not be confirmed.');
            return { value: sandbox.status === 'retired' };
          },
  });
  return {
    retirementPending: candidate !== undefined && observation.state.status !== 'ready',
    selectedRetired:
      observation.state.status === 'ready' && observation.state.value ? candidate : undefined,
  };
}

export function currentSandboxLifecycle(
  observation: { readonly sandbox: SandboxDetail; readonly stale: boolean } | undefined,
  sandboxId: string,
  viewerId?: string,
): SandboxDetail | undefined {
  if (observation === undefined || observation.stale) return undefined;
  const { sandbox } = observation;
  if (sandbox.id !== sandboxId || (viewerId !== undefined && sandbox.owner !== viewerId))
    return undefined;
  return sandbox;
}

export interface RetiredAgentIdentity {
  readonly viewerId: string;
  readonly authEpoch: number;
  readonly agentId: string;
  readonly worktreeId: string;
  readonly workspaceId: string;
  readonly sandboxId: string;
}
export interface RetiredAgentPresentation {
  readonly kind: 'retired';
  readonly identity: RetiredAgentIdentity;
  readonly detail: AgentDetail;
}

export function deriveRetiredPresentation(
  observed: SelectedRetiredAgent | undefined,
  current: {
    readonly viewerId?: string;
    readonly authEpoch?: number;
    readonly agentId?: string;
    readonly authorized: boolean;
  },
): RetiredAgentPresentation | { readonly kind: 'not-retired' } {
  const detail = observed?.detail;
  if (
    !current.authorized ||
    !current.viewerId ||
    current.authEpoch === undefined ||
    !current.agentId ||
    !observed ||
    observed.viewerId !== current.viewerId ||
    observed.authEpoch !== current.authEpoch ||
    !detail ||
    detail.id !== current.agentId ||
    detail.worktree.agentId !== detail.id ||
    detail.worktree.workspaceId !== detail.workspace.id ||
    detail.worktree.sandboxId !== detail.sandbox.id ||
    detail.sandbox.status !== 'retired'
  )
    return { kind: 'not-retired' };
  return {
    kind: 'retired',
    detail,
    identity: {
      viewerId: current.viewerId,
      authEpoch: current.authEpoch,
      agentId: detail.id,
      worktreeId: detail.worktree.id,
      workspaceId: detail.workspace.id,
      sandboxId: detail.sandbox.id,
    },
  };
}
