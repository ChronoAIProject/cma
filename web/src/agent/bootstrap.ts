import type { AgentDetail, SandboxDetail } from '../api/types';
import { sandboxCheckpointCaptureHeld } from '../sandbox/lifecycle';

/** The server proves admission; the browser also checks its exact observed lineage and owner. */
export function bootstrapInputAllowed(
  agent: AgentDetail,
  parent: SandboxDetail,
  owner: string | undefined,
  operationId: string,
): boolean {
  const bootstrap = agent.bootstrap;
  const operation = parent.lifecycle?.operation;
  return (
    owner !== undefined &&
    parent.owner === owner &&
    agent.status === 'starting' &&
    bootstrap !== undefined &&
    operationId !== '' &&
    bootstrap.operationId === operationId &&
    bootstrap.sandboxId === parent.id &&
    bootstrap.sandboxId === agent.sandbox.id &&
    bootstrap.workspaceId === agent.workspace.id &&
    agent.worktree.agentId === agent.id &&
    agent.worktree.workspaceId === agent.workspace.id &&
    agent.worktree.sandboxId === parent.id &&
    parent.status === 'provisioning' &&
    operation !== undefined &&
    operation.phase === 'executing' &&
    (operation.opKind === 'claim_prepared_sandbox' || operation.opKind === 'provision_sandbox')
  );
}

/** Queued messages retain their durable v2 receipt while the same home resumes. */
export function revivalInputAllowed(
  agent: AgentDetail,
  parent: SandboxDetail,
  owner: string | undefined,
): boolean {
  return (
    owner !== undefined &&
    parent.owner === owner &&
    agent.sandbox.id === parent.id &&
    agent.worktree.agentId === agent.id &&
    agent.worktree.workspaceId === agent.workspace.id &&
    agent.worktree.sandboxId === parent.id &&
    ['paused', 'starting', 'ready'].includes(agent.status) &&
    agent.stopReason === undefined &&
    parent.status === 'reviving' &&
    !sandboxCheckpointCaptureHeld(parent) &&
    parent.lifecycle?.operation?.opKind === 'revive_sandbox' &&
    parent.lifecycle.operation.phase === 'executing'
  );
}
