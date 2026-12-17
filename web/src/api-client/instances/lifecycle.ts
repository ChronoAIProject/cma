import { ProtocolError } from '../errors.js';
import {
  array,
  boolean,
  enumeration,
  object,
  optional,
  positiveInteger,
  record,
  tagged,
  text,
  type Output,
} from '../schema.js';

const eligibility = object({
  allowed: boolean,
  reason: optional(
    enumeration('not_active', 'not_paused', 'checkpoint_in_progress', 'work_in_progress'),
  ),
});
export type SandboxLifecycleEligibility = Output<typeof eligibility>;
const currentOperation = object({
  op_id: (value) => {
    const id = text(value);
    if (id.length === 0) throw new ProtocolError('expected a nonempty operation ID');
    return id;
  },
  op_kind: enumeration(
    'claim_prepared_sandbox',
    'provision_sandbox',
    'pause_sandbox',
    'revive_sandbox',
    'update_sandbox_image',
    'retire_sandbox',
  ),
  phase: enumeration('executing', 'fencing_rollback'),
});
// Released servers before the numbered lifecycle report an in-flight
// operation by purpose and stage. Read exactly those released values so a
// client deployed ahead of its server keeps working; this carries no
// operation identity and grants no action.
const releasedPausePhases = [
  'capture_and_publish_checkpoint',
  'pause_agents',
  'teardown_runtime',
  'publish_paused',
  'resume_writers',
] as const;
const releasedRevivePhases = [
  'checkpoint_verification',
  'runtime_provisioning',
  'credential_delivery',
  'home_restore',
  'conversation_reopen',
  'queued_message_delivery',
  'publish_active',
] as const;
const releasedOperation = tagged(
  {
    pause: object({
      purpose: enumeration('pause'),
      phase: enumeration(...releasedPausePhases),
      started_at: text,
    }),
    revive: object({
      purpose: enumeration('revive'),
      phase: enumeration(...releasedRevivePhases),
      started_at: text,
    }),
    image_rotation: object({
      purpose: enumeration('image_rotation'),
      phase: enumeration(
        'capture_and_publish_checkpoint',
        'pause_agents',
        'teardown_runtime',
        ...releasedRevivePhases,
      ),
      started_at: text,
    }),
  },
  'purpose',
);
export type SandboxOperation = Output<typeof currentOperation>;
/** A released operation has neither an operation ID nor a numbered kind. */
export type ReleasedSandboxOperation = Output<typeof releasedOperation> & {
  readonly op_id?: undefined;
  readonly op_kind?: undefined;
};
const operation = (value: unknown): SandboxOperation | ReleasedSandboxOperation =>
  'purpose' in record(value) ? releasedOperation(value) : currentOperation(value);
const interruption = object({
  cause: enumeration('out_of_memory', 'runtime_restarted', 'runtime_unavailable'),
  detected_at: text,
  memory_limit_mib: positiveInteger,
});
export type SandboxInterruption = Output<typeof interruption>;
export const sandboxLifecycleResult = object({
  state: enumeration('in_progress', 'recoverable_pending', 'failed'),
  code: optional(text),
  operation_id: optional(text),
  started_at: optional(text),
  result_due_at: optional(text),
  continuing: boolean,
  owner_slot_released: optional(boolean),
  actions: array(enumeration('observe', 'retire')),
  retry_after_seconds: optional(positiveInteger),
});
export const sandboxLifecycle = object({
  result: optional(sandboxLifecycleResult),
  pause: eligibility,
  revive: eligibility,
  operation: optional(operation),
  interruption: optional(interruption),
});
export type SandboxLifecycle = Output<typeof sandboxLifecycle>;
