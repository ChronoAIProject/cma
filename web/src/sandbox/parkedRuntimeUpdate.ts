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
  const operation = lifecycle?.operation;
  const result = sandboxCurrentOperationResult(lifecycle);
  return (
    ((status === 'rotating' && operation?.opKind === 'update_sandbox_image') ||
      (status === 'reviving' && operation?.opKind === 'revive_sandbox')) &&
    result?.code === 'runtime_update_parked' &&
    result.state === 'failed' &&
    !result.continuing &&
    (runtimeUpdate === undefined ||
      (runtimeUpdate.state === 'failed' && runtimeUpdate.completedAt === undefined))
  );
}
