import type { SandboxSummary as WireSandboxSummary } from '@cma/client';
import { runtimeUpdate, sandboxLifecycle } from '../api/rest/hierarchy';
import type { SandboxLifecycle, SandboxStatus } from '../api/types';
import { statusLabel, statusTone } from '../vocabulary/status';
import {
  sandboxHasParkedRuntimeUpdate,
  type SandboxRuntimeObservation,
} from './parkedRuntimeUpdate';

type OperationKind = NonNullable<SandboxLifecycle['operation']>['opKind'];

type WireStatusObservation = Pick<
  WireSandboxSummary,
  'agent_count' | 'status' | 'lifecycle' | 'runtime_update'
>;

export type SandboxStatusObservation = SandboxRuntimeObservation | WireStatusObservation;

const operationStatus = {
  claim_prepared_sandbox: 'provisioning',
  provision_sandbox: 'provisioning',
  pause_sandbox: 'pausing',
  revive_sandbox: 'reviving',
  update_sandbox_image: 'rotating',
  retire_sandbox: 'retiring',
} as const satisfies Record<OperationKind, SandboxStatus>;

const groups = {
  active: 'live',
  paused: 'paused',
  failed: 'needs_attention',
  provisioning: 'changing',
  pausing: 'changing',
  reviving: 'changing',
  rotating: 'changing',
  retiring: 'deleting',
  retired: 'hidden',
} as const satisfies Record<SandboxStatus, string>;

function effectiveStatus(
  observation: SandboxRuntimeObservation,
  deletionRequested: boolean,
): SandboxStatus {
  const { status, lifecycle } = observation;
  if (status === 'retired') return status;
  if (status === 'retiring' || deletionRequested) return 'retiring';
  if (status === 'failed') return status;
  // The current operation can precede its raw status transition. A previous
  // outcome or a queued runtime update does not describe an operation in flight.
  const kind = lifecycle?.operation?.opKind;
  return kind === undefined ? status : operationStatus[kind];
}

/** Apply the same status word, tone and inventory group to the facts a caller can see. */
export function sandboxStatusPresentation(
  observation: SandboxStatusObservation,
  deletionRequested = false,
) {
  const sandbox =
    'agent_count' in observation
      ? {
          status: observation.status,
          lifecycle: sandboxLifecycle(observation.lifecycle),
          runtimeUpdate: observation.runtime_update && runtimeUpdate(observation.runtime_update),
        }
      : observation;
  const status = effectiveStatus(sandbox, deletionRequested);
  if (!deletionRequested && sandboxHasParkedRuntimeUpdate(sandbox))
    return {
      status,
      group: 'needs_attention' as const,
      label: 'Runtime update needs attention',
      tone: 'error' as const,
    };
  return { status, group: groups[status], label: statusLabel(status), tone: statusTone(status) };
}
