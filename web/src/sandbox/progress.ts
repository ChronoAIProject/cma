import type { AgentDetail, SandboxDetail, SandboxEvent, WorkspaceDetail } from '../api/types';
import type { StepStatusLabel } from '../vocabulary/status';

export interface ProvisioningStep {
  readonly label: string;
  readonly status: StepStatusLabel;
  readonly detail?: string;
}

/** Setup progress comes from the canonical state and its recorded publication. */
export function sandboxProgress(
  sandbox: SandboxDetail,
  events: readonly SandboxEvent[],
): ProvisioningStep[] {
  const failed = sandbox.status === 'failed';
  const ready =
    !failed &&
    (sandbox.status === 'active' ||
      events.some(
        (event) =>
          event.sandboxId === sandbox.id &&
          event.kind.type === 'status_changed' &&
          event.kind.to === 'active',
      ));
  return [
    {
      label: 'Preparing the Sandbox',
      status: ready
        ? 'Done'
        : failed
          ? "Didn't work"
          : sandbox.status === 'paused'
            ? 'Paused'
            : 'In progress',
      detail: failed ? sandbox.failure?.detail : undefined,
    },
    { label: 'Ready', status: ready ? 'Done' : 'Waiting' },
  ];
}

export function workspaceProgress(
  workspace: WorkspaceDetail,
  events: readonly SandboxEvent[],
): ProvisioningStep[] {
  const ready =
    workspace.status === 'ready' ||
    events.some(
      (event) =>
        event.sandboxId === workspace.sandboxId &&
        event.kind.type === 'workspace_ready' &&
        event.kind.workspace_id === workspace.id,
    );
  const prepared = ready || workspace.resolvedCommit !== undefined;
  const failed = workspace.status === 'failed';
  return [
    {
      label:
        workspace.source.type === 'git_repository' ? 'Cloning repository' : 'Creating directory',
      status: prepared ? 'Done' : failed ? "Didn't work" : 'In progress',
    },
    {
      label: 'Running setup',
      status: ready ? 'Done' : prepared ? (failed ? "Didn't work" : 'In progress') : 'Waiting',
    },
    { label: 'Ready', status: ready ? 'Done' : 'Waiting' },
  ];
}

export function agentProgress(
  agent: AgentDetail,
  events: readonly SandboxEvent[],
): ProvisioningStep[] {
  const ready =
    agent.readyAt !== undefined ||
    ['ready', 'working', 'waiting_approval', 'paused', 'stopped'].includes(agent.status) ||
    events.some(
      (event) =>
        event.sandboxId === agent.sandbox.id &&
        event.kind.type === 'agent_status_changed' &&
        event.kind.agent_id === agent.id &&
        event.kind.to === 'ready',
    );
  const worktree = agent.worktree.status === 'ready' || ready;
  return [
    {
      label: 'Creating worktree',
      status: worktree
        ? 'Done'
        : agent.worktree.status === 'failed'
          ? "Didn't work"
          : 'In progress',
    },
    {
      label: 'Preparing the agent',
      status: ready
        ? 'Done'
        : worktree
          ? agent.status === 'failed'
            ? "Didn't work"
            : 'In progress'
          : 'Waiting',
    },
    { label: 'Ready', status: ready ? 'Done' : 'Waiting' },
  ];
}
