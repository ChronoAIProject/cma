import { ProtocolError } from '../errors.js';
import {
  array,
  boolean,
  enumeration,
  object,
  optional,
  positiveInteger,
  text,
  type Output,
} from '../schema.js';

const eligibility = object({
  allowed: boolean,
  reason: optional(enumeration('not_active', 'not_paused', 'work_in_progress')),
});
export type SandboxLifecycleEligibility = Output<typeof eligibility>;
const operation = object({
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
export type SandboxLifecycleOperation = Output<typeof operation>;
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
