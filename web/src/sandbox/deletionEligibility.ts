import type { SandboxSummary, WorkspaceSummary } from '../api/types';
import {
  sandboxCurrentOperationResult,
  sandboxHasParkedRuntimeUpdate,
} from './parkedRuntimeUpdate';
export { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';

const CHECKING = 'Checking the current Sandbox status.';
const WAIT = 'Wait for the current Sandbox operation to finish.';

export function sandboxDeletionReason(
  sandbox: SandboxSummary,
  context: {
    readonly busy?: boolean;
    readonly stale?: boolean;
    readonly lifecycleBusy?: boolean;
  } = {},
): string | undefined {
  if (sandbox.status === 'retired') return 'This Sandbox has been deleted.';
  if (sandbox.status === 'retiring') return 'Deletion is already in progress.';
  if (context.stale) return CHECKING;
  if (context.busy) return WAIT;

  const { status, lifecycle } = sandbox;
  const operation = lifecycle?.operation;
  const result = sandboxCurrentOperationResult(lifecycle);
  const hasRetireAction = result?.actions.includes('retire') === true;
  const stalledRotation =
    status === 'rotating' &&
    operation?.opKind === 'update_sandbox_image' &&
    result?.code === 'runtime_update_stalled' &&
    result.state === 'recoverable_pending' &&
    result.continuing;
  const canRetireDuringOperation =
    hasRetireAction &&
    ((status === 'provisioning' &&
      (operation?.opKind === 'claim_prepared_sandbox' ||
        operation?.opKind === 'provision_sandbox')) ||
      (status === 'pausing' && operation?.opKind === 'pause_sandbox') ||
      (status === 'reviving' && operation?.opKind === 'revive_sandbox') ||
      stalledRotation ||
      sandboxHasParkedRuntimeUpdate(sandbox));
  if (canRetireDuringOperation) return undefined;
  if (operation?.opKind === 'pause_sandbox' && result !== undefined)
    return 'Deletion is unavailable for this pause. View progress for the latest status.';
  if (
    context.lifecycleBusy ||
    operation !== undefined ||
    status === 'pausing' ||
    status === 'reviving' ||
    status === 'rotating'
  )
    return WAIT;
  return undefined;
}

/**
 * Why a Workspace cannot be deleted now, matching the removal contract.
 *
 * Unlike Agent or Workspace creation, removing a Workspace does not require an
 * active parent Sandbox — a normally paused Sandbox can accept removal — while
 * runtime rotation and active lifecycle operations still block removal until
 * they settle.
 */
export function workspaceDeletionReason(
  sandbox: SandboxSummary,
  workspace: Pick<WorkspaceSummary, 'status'>,
  context: {
    readonly busy?: boolean;
    readonly stale?: boolean;
    readonly lifecycleBusy?: boolean;
  } = {},
): string | undefined {
  if (workspace.status === 'removing') return 'Deletion is already in progress.';
  if (workspace.status === 'removed') return 'This Workspace has been deleted.';
  if (context.stale) return CHECKING;
  if (sandbox.status === 'retired') return 'The Sandbox has been deleted.';
  if (sandbox.status === 'retiring') return 'The Sandbox is being deleted.';
  if (context.busy || context.lifecycleBusy) return WAIT;
  if (
    sandbox.status === 'rotating' ||
    sandbox.lifecycle?.operation?.opKind === 'update_sandbox_image'
  )
    return 'Wait for the Sandbox runtime update to finish.';
  if (
    sandbox.lifecycle?.operation !== undefined ||
    sandbox.status === 'pausing' ||
    sandbox.status === 'reviving'
  )
    return WAIT;
  return undefined;
}
