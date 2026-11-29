import type { SandboxSummary } from '../api/types';
import { sandboxPauseResult, sandboxRetirementDuringRevive } from './lifecycle';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
export { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';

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
  if (context.stale) return 'Checking the current Sandbox status.';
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
