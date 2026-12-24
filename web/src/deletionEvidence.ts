import { ApiError, type AccessibleAgent } from '@cma/client';
import { agentDetail } from './api/rest/hierarchy';
import type { AgentDetail, SandboxDetail, WorkspaceDetail } from './api/types';
import type { Conclude } from './data/read/useOutcomes';
import type { DeleteAction, DeletionRequest } from './deletion';
import { forgetDeletion, restoreDeletions, sameDeletionRequest } from './deletionRecovery';
import { sandboxActionResource } from './sandbox/sandboxActionRequest';
import { currentSuccessToast, invalidateToastResult } from './state/toasts';

/** Whoever reads now, and the Agent that the page shows. */
export interface ReadPermission {
  readonly viewerId: string;
  readonly authEpoch: number;
  readonly authorized: boolean;
  readonly selectedAgentId?: string;
}

export function targetId(action: DeleteAction) {
  return action.kind === 'delete_sandbox'
    ? action.sandboxId
    : action.kind === 'remove_workspace'
      ? action.workspaceId
      : action.agentId;
}

export function acceptedDeletionForTarget(
  requests: readonly DeletionRequest[],
  kind: DeleteAction['kind'],
  id: string | undefined,
) {
  const matches = requests.filter(
    (request) => request.action.kind === kind && targetId(request.action) === id,
  );
  return matches.length === 1 && matches[0]?.accepted ? matches[0] : undefined;
}

function hasRetiredParent(detail: AgentDetail, id: string) {
  return (
    detail.id === id &&
    detail.worktree.agentId === id &&
    detail.worktree.workspaceId === detail.workspace.id &&
    detail.worktree.sandboxId === detail.sandbox.id &&
    detail.sandbox.status === 'retired'
  );
}

function isDeleted(detail: AgentDetail, { stop }: DeletionRequest) {
  const { sandbox, status, workspace, worktree } = detail;
  return (
    status === 'deleted' &&
    worktree.agentId === detail.id &&
    worktree.status === 'removed' &&
    (!stop ||
      (sandbox.id === stop.sandboxId &&
        workspace.id === stop.workspaceId &&
        worktree.id === stop.worktreeId &&
        worktree.sandboxId === stop.sandboxId &&
        worktree.workspaceId === stop.workspaceId))
  );
}

/**
 * Concludes from the reads of the app that an accepted deletion is complete. A missing resource
 * is never proof of that. Call each function before a request and what it returns with the
 * outcome: a request proves nothing about a deletion that was accepted after it began.
 */
export function collectDeletionEvidence(
  viewerId: string,
  onSettled: (request: DeletionRequest) => void,
  onAgent: (permission: ReadPermission, detail?: AgentDetail) => void,
) {
  let active = false;
  let permission: ReadPermission | undefined;
  const latestAgentReads = new Map<string, object>();

  const accepted = (kind: DeleteAction['kind'], id: string | undefined) =>
    acceptedDeletionForTarget(restoreDeletions(viewerId), kind, id);
  const settle = (request: DeletionRequest) => {
    const current = accepted(request.action.kind, targetId(request.action));
    if (!current || !sameDeletionRequest(current, request)) return;
    forgetDeletion(viewerId, request.key);
    onSettled(request);
  };
  /** The outcome counts only if the same account may still read. */
  const whilePermitted = () => {
    const before = permission;
    return () => active && before?.authorized === true && permission === before;
  };

  const sandbox = (id: string): Conclude<SandboxDetail> => {
    const permitted = whilePermitted();
    const request = accepted('delete_sandbox', id);
    const toast =
      permission && currentSuccessToast(viewerId, permission.authEpoch, sandboxActionResource(id));
    return ({ value: detail, error }) => {
      if (!permitted()) return;
      if (error) {
        if (toast && error instanceof ApiError && [401, 403, 404].includes(error.status))
          invalidateToastResult(toast);
        return;
      }
      if (detail.id !== id) return;
      if (request && detail.status === 'retired') settle(request);
      if (
        toast &&
        (detail.lifecycle?.operation !== undefined ||
          !toast.scope.stateRevision.startsWith(`${detail.status}:`))
      )
        invalidateToastResult(toast);
    };
  };

  const workspace = (id: string): Conclude<WorkspaceDetail> => {
    const permitted = whilePermitted();
    const request = accepted('remove_workspace', id);
    return ({ value: detail }) => {
      if (request && permitted() && detail?.id === id && detail.status === 'removed')
        settle(request);
    };
  };

  const agent = (id: string, provesDeletion = true): Conclude<AgentDetail | undefined> => {
    const permitted = whilePermitted();
    const reader = permission;
    const before = restoreDeletions(viewerId);
    const read = {};
    latestAgentReads.set(id, read);
    return ({ value: detail }) => {
      if (latestAgentReads.get(id) !== read) return;
      latestAgentReads.delete(id);
      if (!permitted()) return;
      const retired = detail !== undefined && hasRetiredParent(detail, id);
      if (reader?.selectedAgentId === id) onAgent(reader, retired ? detail : undefined);
      if (detail?.id !== id) return;
      const parent = acceptedDeletionForTarget(before, 'delete_sandbox', detail.sandbox.id);
      if (retired && parent) settle(parent);
      const request = acceptedDeletionForTarget(before, 'delete_agent', id);
      if (provesDeletion && request && isDeleted(detail, request)) settle(request);
    };
  };

  return {
    sandbox,
    workspace,
    agent,
    /** What everybody with access can read. It shows a retired parent, but not a deleted Agent. */
    accessibleAgent(id: string): Conclude<AccessibleAgent> {
      const conclude = agent(id, false);
      return ({ value, error }) =>
        conclude(
          error ? { error } : { value: value.access === 'shared' ? undefined : agentDetail(value) },
        );
    },
    authorize(current: ReadPermission) {
      permission = current;
    },
    activate() {
      active = true;
      return () => {
        active = false;
      };
    },
  };
}
