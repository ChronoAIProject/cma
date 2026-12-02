import type { SandboxSummary, WorkspaceSummary } from '../api/types';
import { sandboxPauseResult, sandboxRetirementDuringRevive } from './lifecycle';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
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
  const operation = sandbox.lifecycle?.operation;
  const result = sandbox.lifecycle?.result;
  const pause = sandboxPauseResult(sandbox);
  const canRetireDuringPause = pause?.actions.includes('retire') === true;
  const canRetireStalledRotation =
    sandbox.status === 'rotating' &&
    operation?.purpose === 'image_rotation' &&
    result?.code === 'runtime_update_stalled' &&
    result.state === 'recoverable_pending' &&
    result.continuing &&
    result.startedAt === operation.startedAt &&
    result.actions.includes('retire');
  const canCancelOperation =
    canRetireStalledRotation ||
    canRetireDuringPause ||
    sandboxRetirementDuringRevive(sandbox) ||
    (sandbox.status === 'rotating' && sandboxHasParkedRuntimeUpdate(sandbox));
  if (context.busy) return WAIT;
  // The current pause result has already checked whether retirement can preserve the checkpoint.
  if (sandbox.lifecycle?.checkpoint !== undefined && !canRetireDuringPause)
    return pause === undefined ? WAIT : 'Wait for the Sandbox to finish saving before deleting it.';
  if (pause !== undefined && !canCancelOperation)
    return 'Deletion is unavailable for this pause. View progress for the latest status.';
  if ((context.lifecycleBusy || operation !== undefined) && !canCancelOperation) return WAIT;
  return undefined;
}

/**
 * Why a Workspace cannot be deleted now, matching the removal contract.
 *
 * Unlike Agent or Workspace creation, removing a Workspace does not require an
 * active parent Sandbox — a normally paused Sandbox can accept removal — while
 * checkpoint capture, runtime rotation, and active lifecycle operations still
 * block removal until they settle.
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
  if (sandbox.lifecycle?.checkpoint !== undefined) return 'Wait for the Sandbox to finish saving.';
  if (sandbox.status === 'rotating' || sandbox.lifecycle?.operation?.purpose === 'image_rotation')
    return 'Wait for the Sandbox runtime update to finish.';
  if (
    sandbox.lifecycle?.operation !== undefined ||
    sandbox.status === 'pausing' ||
    sandbox.status === 'reviving'
  )
    return WAIT;
  return undefined;
}
