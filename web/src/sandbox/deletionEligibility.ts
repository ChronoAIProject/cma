import type { SandboxSummary, WorkspaceSummary } from '../api/types';
import { sandboxCheckpointCaptureHeld } from './lifecycle';
import {
  sandboxCurrentOperationResult,
  sandboxHasParkedRuntimeUpdate,
} from '../vocabulary/parkedRuntimeUpdate';
export { sandboxHasParkedRuntimeUpdate } from '../vocabulary/parkedRuntimeUpdate';

const CHECKING = 'Checking the current Sandbox status.';
const WAIT = 'Wait for the current Sandbox operation to finish.';
const SAVING = 'Wait for the Sandbox to finish saving.';
const PARKED_WITHOUT_RETIRE =
  'This runtime update result does not allow deletion. Resume the Sandbox or retry the update first.';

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
      stalledRotation);
  // A held checkpoint capture refuses retirement unless the server admits
  // retiring the pause that is taking it.
  const retiresCapturingPause =
    hasRetireAction && status === 'pausing' && operation?.opKind === 'pause_sandbox';
  if (sandboxCheckpointCaptureHeld(sandbox) && !retiresCapturingPause) return SAVING;
  if (canRetireDuringOperation) return undefined;
  if (operation?.opKind === 'pause_sandbox' && result !== undefined)
    return 'Deletion is unavailable for this pause. View progress for the latest status.';
  // A parked runtime update has no current operation. Its settled result alone
  // says whether the owner may retire the environment now, even while the
  // retained lifecycle request is still reported busy.
  if (sandboxHasParkedRuntimeUpdate(sandbox))
    return lifecycle?.result?.actions.includes('retire') === true
      ? undefined
      : PARKED_WITHOUT_RETIRE;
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
  // Matches the removal contract's not-ready refusal while a capture is held.
  if (sandboxCheckpointCaptureHeld(sandbox)) return SAVING;
  if (
    sandbox.lifecycle?.operation !== undefined ||
    sandbox.status === 'pausing' ||
    sandbox.status === 'reviving'
  )
    return WAIT;
  return undefined;
}
