import { ApiError } from '@cma/client';
import { DeletionBlocked } from './agent/stopDeletion';
import type { CmaWebClient } from './api/client';
import type { AgentEvent, AgentStatus, Failure, SandboxEvent } from './api/types';
import { agentDeletionReason, type AgentDeletionPermissions } from './agent/deletionEligibility';
export type { AgentDeletionPermissions } from './agent/deletionEligibility';
import type { TreeAction } from './shell/Tree';
import type { ProvisioningStep } from './sandbox/progress';
import { readSandboxHistory } from './sandbox/eventHistory';
import { sandboxRetirementFailed, sandboxRetirementWaitExceeded } from './sandbox/lifecycle';
import {
  sandboxDeletionReason,
  sandboxHasParkedRuntimeUpdate,
  workspaceDeletionReason,
} from './sandbox/deletionEligibility';

export type DeleteAction = Extract<
  TreeAction,
  { kind: 'delete_sandbox' | 'remove_workspace' | 'delete_agent' }
>;
export interface DeletionRequest {
  readonly action: DeleteAction;
  readonly key: string;
  readonly accepted: boolean;
  readonly acceptedAt?: string;
  readonly checkUnavailable?: 403 | 404;
  readonly deleteSent?: boolean;
  readonly stop?: {
    readonly key: string;
    readonly phase: 'requested' | 'accepted' | 'blocked';
    readonly sandboxId: string;
    readonly workspaceId: string;
    readonly worktreeId: string;
  };
}
export interface DeletionObservation {
  readonly name: string;
  readonly sandboxId?: string;
  readonly complete: boolean;
  readonly inProgress?: boolean;
  readonly retirementDelayed?: boolean;
  readonly retirementFailed?: boolean;
  readonly stopsRuntimeUpdate?: boolean;
  readonly agent?: {
    readonly status: AgentStatus;
    readonly workspaceId: string;
    readonly worktreeId: string;
  };
  readonly stopsAgent?: boolean;
  readonly blocked?: string;
  readonly failure?: Failure;
  readonly steps: readonly ProvisioningStep[];
  readonly events: readonly SandboxEvent[];
  readonly agentEvents?: readonly AgentEvent[];
  readonly observedAt: string;
}

export function deletionTarget(action: DeleteAction): string {
  return action.kind === 'delete_sandbox'
    ? 'Sandbox'
    : action.kind === 'remove_workspace'
      ? 'Workspace'
      : 'Agent';
}

export { deletionStorageKey, restoreDeletion } from './deletionRecovery';

export async function requestDeletion(client: CmaWebClient, request: DeletionRequest) {
  const options = { idempotencyKey: request.key };
  const action = request.action;
  if (action.kind === 'delete_sandbox') await client.deleteSandbox(action.sandboxId, options);
  else if (action.kind === 'remove_workspace')
    await client.removeWorkspace(action.workspaceId, options);
  else await client.deleteAgent(action.agentId, options);
}

function step(label: string, done: boolean, started: boolean): ProvisioningStep {
  return { label, status: done ? 'Done' : started ? 'In progress' : 'Waiting' };
}

export function deletionUnavailableStatus(error: unknown) {
  return error instanceof ApiError && (error.status === 403 || error.status === 404)
    ? error.status
    : undefined;
}

export class DeletionTargetUnavailable extends Error {
  constructor(readonly status: 403 | 404) {
    super('Deletion target unavailable');
  }
}

async function deletionDetail<T>(read: Promise<T>, accepted: boolean): Promise<T> {
  try {
    return await read;
  } catch (error) {
    const status = deletionUnavailableStatus(error);
    if (accepted && status) throw new DeletionTargetUnavailable(status);
    throw error;
  }
}

async function optionalDeletionRead<T>(
  read: Promise<T>,
  fallback: T,
  optional: boolean,
): Promise<T> {
  try {
    return await read;
  } catch (error) {
    if (optional && deletionUnavailableStatus(error)) return fallback;
    throw error;
  }
}

export async function observeDeletion(
  client: CmaWebClient,
  action: DeleteAction,
  signal: AbortSignal,
  accepted: boolean,
  previous: readonly SandboxEvent[] = [],
  previousAgentEvents: readonly AgentEvent[] = [],
  authority?: {
    readonly viewerId: string;
    readonly permissions: AgentDeletionPermissions;
    readonly stopBeforeDelete?: boolean;
  },
): Promise<DeletionObservation> {
  if (action.kind === 'delete_sandbox') {
    const sandbox = await deletionDetail(
      client.readSandbox(action.sandboxId, { signal }),
      accepted,
    );
    if (sandbox.id !== action.sandboxId)
      throw new Error('Deletion status referred to another Sandbox.');
    const complete = sandbox.status === 'retired';
    const retirementFailed = sandboxRetirementFailed(sandbox);
    const inProgress = sandbox.status === 'retiring' && !retirementFailed;
    const events =
      accepted || complete || inProgress || retirementFailed
        ? await optionalDeletionRead(
            readSandboxHistory(client, sandbox.id, signal, previous),
            previous,
            accepted || complete,
          )
        : [];
    // Retirement publishes no public per-stage events; its stages settle together.
    return {
      name: sandbox.name,
      observedAt: new Date().toISOString(),
      complete,
      inProgress,
      retirementDelayed: sandboxRetirementWaitExceeded(sandbox),
      retirementFailed,
      stopsRuntimeUpdate: sandboxHasParkedRuntimeUpdate(sandbox),
      events,
      blocked: sandboxDeletionReason(sandbox),
      steps: [
        step('Stop Agents', complete, accepted || inProgress),
        step('Remove Sandbox runtime', complete, false),
        step('Deletion confirmed', complete, complete),
      ],
    };
  }
  if (action.kind === 'remove_workspace') {
    const workspace = await deletionDetail(
      client.readWorkspace(action.workspaceId, { signal }),
      accepted,
    );
    if (workspace.id !== action.workspaceId)
      throw new Error('Deletion status referred to another Workspace.');
    const complete = workspace.status === 'removed';
    const sandbox = await optionalDeletionRead(
      client.readSandbox(workspace.sandboxId, { signal }),
      undefined,
      accepted || complete,
    );
    if (sandbox && sandbox.id !== workspace.sandboxId)
      throw new Error('Deletion status referred to another Sandbox.');
    const live = workspace.agents.some(
      (agent) => !['stopped', 'failed', 'deleted'].includes(agent.status),
    );
    const agentsRemoved = complete || workspace.agents.every((agent) => agent.status === 'deleted');
    const events =
      (accepted || complete) && sandbox
        ? await optionalDeletionRead(
            readSandboxHistory(client, sandbox.id, signal, previous),
            previous,
            accepted || complete,
          )
        : [];
    return {
      name: workspace.name,
      observedAt: new Date().toISOString(),
      complete,
      events,
      blocked: sandbox && workspaceDeletionReason(sandbox, workspace),
      failure: workspace.status === 'failed' ? workspace.failure : undefined,
      steps: [
        step('Stop Agents', complete || !live, accepted || workspace.status === 'removing'),
        step('Remove Agents and Worktrees', agentsRemoved, !live),
        step('Remove Workspace files', complete, agentsRemoved && workspace.status === 'removing'),
        step('Deletion confirmed', complete, complete),
      ],
    };
  }
  const agent = await deletionDetail(client.readAgent(action.agentId, { signal }), accepted);
  if (agent.id !== action.agentId || agent.worktree.agentId !== agent.id)
    throw new DeletionBlocked('Deletion status referred to another Agent or Worktree.');
  const complete = agent.status === 'deleted' && agent.worktree.status === 'removed';
  const stopsAgent = !['stopped', 'failed', 'deleted'].includes(agent.status);
  let blocked = stopsAgent
    ? 'Stop this Agent before deleting it and its Worktree.'
    : agent.sandbox.status === 'paused'
      ? 'Resume the Sandbox before deleting this Agent.'
      : undefined;
  if (authority) {
    signal.throwIfAborted();
    const parent = await optionalDeletionRead(
      client.readSandbox(agent.sandbox.id, { signal }),
      undefined,
      accepted || complete,
    );
    if (
      (parent && parent.id !== agent.sandbox.id) ||
      agent.worktree.sandboxId !== agent.sandbox.id ||
      agent.worktree.workspaceId !== agent.workspace.id
    )
      throw new DeletionBlocked('Deletion status referred to another parent or Worktree.');
    signal.throwIfAborted();
    if (parent)
      blocked = agentDeletionReason(
        agent.status,
        authority.permissions,
        parent,
        authority.viewerId,
        authority.stopBeforeDelete,
      );
  }
  const agentEvents = [...previousAgentEvents];
  if (accepted || complete) {
    let cursor = agentEvents.at(-1)?.seq ?? 0;
    for (;;) {
      const page = await optionalDeletionRead(
        client.readAgentEvents(agent.id, { cursor, signal }),
        undefined,
        accepted || complete,
      );
      if (!page) break;
      for (const event of page.items) {
        if (!Number.isSafeInteger(event.seq) || event.seq <= cursor)
          throw new Error('Agent deletion events did not advance.');
        agentEvents.push(event);
        cursor = event.seq;
      }
      if (page.next === undefined) break;
      if (page.next !== cursor || page.items.length === 0)
        throw new Error('Agent deletion event cursor did not advance.');
    }
  }
  // Agent deletion publishes no public per-stage events; its stages settle together.
  const removed = agent.worktree.status === 'removed';
  return {
    sandboxId: agent.sandbox.id,
    agent: { status: agent.status, workspaceId: agent.workspace.id, worktreeId: agent.worktree.id },
    stopsAgent,
    name: agent.title?.trim() || 'Untitled agent',
    observedAt: new Date().toISOString(),
    complete,
    events: [],
    agentEvents,
    blocked,
    steps: [
      step('Confirm Agent stopped', complete, accepted),
      step('Remove Agent files', complete, complete),
      step('Remove Worktree', removed, complete),
      step('Deletion confirmed', complete, removed),
    ],
  };
}
