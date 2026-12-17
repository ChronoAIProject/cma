import type { SandboxLifecycle, SandboxRuntimeUpdate, SandboxStatus } from '../api/types';

type Operation = NonNullable<SandboxLifecycle['operation']>;

export interface SandboxRuntimeObservation {
  readonly status: SandboxStatus;
  readonly lifecycle?: {
    readonly operation?: Pick<Operation, 'opId' | 'opKind'>;
    readonly result?: SandboxLifecycle['result'];
  };
  readonly runtimeUpdate?: SandboxRuntimeUpdate;
}

export function sandboxCurrentOperationResult(lifecycle: SandboxRuntimeObservation['lifecycle']) {
  const operationId = lifecycle?.operation?.opId;
  const result = lifecycle?.result;
  return operationId && result?.operationId === operationId ? result : undefined;
}

/** Presentation evidence from one authorized observation; never an action permission. */
export function sandboxHasParkedRuntimeUpdate(sandbox: SandboxRuntimeObservation): boolean {
  const { status, lifecycle, runtimeUpdate } = sandbox;
  const result = lifecycle?.result;
  // The server ties the settled result to the retained image-update lease.
  return (
    (status === 'active' || status === 'paused') &&
    lifecycle?.operation === undefined &&
    result?.code === 'runtime_update_parked' &&
    result.state === 'failed' &&
    !result.continuing &&
    Boolean(result.operationId) &&
    (runtimeUpdate === undefined ||
      (runtimeUpdate.state === 'failed' &&
        runtimeUpdate.completedAt === undefined &&
        result.startedAt !== undefined &&
        runtimeUpdate.startedAt === result.startedAt))
  );
}
