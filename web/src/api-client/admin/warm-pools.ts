import type { ResolvedConfig } from '../config.js';
import { ValidationError } from '../errors.js';
import type { OperationOptions } from '../http.js';
import { identity, read, segment } from '../resources.js';
import {
  array,
  boolean,
  enumeration,
  integer,
  nullable,
  object,
  optional,
  text,
  type Output,
} from '../schema.js';

export const warmPoolFailure = object({
  phase: text,
  reason: text,
  subreason: optional(text),
  observed_at_ms: integer,
  retry_after_ms: integer,
});
export type WarmPoolFailure = Output<typeof warmPoolFailure>;

const poolFields = {
  id: text,
  revision: integer,
  image: text,
  config_sha256: optional(text),
  cpu_millis: integer,
  memory_mib: integer,
  target_replicas: integer,
  provider_target_replicas: optional(integer),
  ready_replicas: nullable(integer),
  observed: boolean,
  status: enumeration('pending', 'ready', 'disabled', 'unavailable'),
  retirement_status: optional(enumeration('pending', 'drained')),
  resource_name: nullable(text),
  error: nullable(text),
  reconciliation_failure: optional(warmPoolFailure),
  /** The deployment-seeded shared desktop pool; older servers omit it. */
  machine: optional(boolean),
  current_runtime: optional(boolean),
} as const;
export const warmPoolView = object(poolFields);
export type WarmPoolView = Output<typeof warmPoolView>;

const disabledPool = object({
  id: text,
  cpu_millis: integer,
  memory_mib: integer,
  target_replicas: integer,
  ready_replicas: nullable(integer),
});
const configuredPool = object({ ...poolFields, disabled_pool: optional(nullable(disabledPool)) });
export type ConfiguredWarmPool = Output<typeof configuredPool>;

export const warmPoolList = object({
  items: array(warmPoolView),
  default_image: text,
  default_cpu_millis: integer,
  default_memory_mib: integer,
  default_config_sha256: optional(nullable(text)),
  available: boolean,
  /** Configured shared desktop image; null when none is configured, absent from older servers. */
  machine_image: optional(nullable(text)),
  machine_config_sha256: optional(nullable(text)),
  /** A selected pool can have no ready spares. Only explicit null denotes an empty slot. */
  default_selectable_pool_id: optional(nullable(text)),
  machine_selectable_pool_id: optional(nullable(text)),
  default_claim_pool_id: optional(nullable(text)),
  machine_claim_pool_id: optional(nullable(text)),
  default_capacity_pool_id: optional(nullable(text)),
  machine_capacity_pool_id: optional(nullable(text)),
  runtime_versions: optional(array(object({ image: text, version: text }))),
});
export type WarmPoolList = Output<typeof warmPoolList>;

export interface ConfigureWarmPoolBody {
  readonly runtime?: 'standard' | 'machine';
  readonly cpu_millis: number;
  readonly memory_mib: number;
  readonly target_replicas: number;
}

export interface ResizeWarmPoolBody {
  readonly expected_revision: number;
  readonly target_replicas: number;
}

export interface ReconcileWarmPoolBody {
  readonly expected_revision: number;
}

export function validateWarmPoolRevision(body: { readonly expected_revision: number }) {
  if (!Number.isSafeInteger(body.expected_revision) || body.expected_revision < 1)
    throw new ValidationError('expected_revision must be a positive integer');
}

export function validateWarmPoolTarget(body: ConfigureWarmPoolBody | ResizeWarmPoolBody) {
  if (
    !Number.isInteger(body.target_replicas) ||
    body.target_replicas < 0 ||
    body.target_replicas > 1000
  )
    throw new ValidationError('target_replicas must be an integer between 0 and 1000');
  if ('cpu_millis' in body) {
    if (body.target_replicas === 0) throw new ValidationError('a new pool needs a positive target');
    if (body.runtime !== undefined && body.runtime !== 'standard' && body.runtime !== 'machine')
      throw new ValidationError('unknown warm pool runtime');
    for (const value of [body.cpu_millis, body.memory_mib])
      if (!Number.isInteger(value) || value < 1 || value > 1_048_576)
        throw new ValidationError(
          'pool CPU and memory must be positive integers within deployment limits',
        );
  } else {
    validateWarmPoolRevision(body);
  }
}

export function listWarmPools(config: ResolvedConfig, options: OperationOptions = {}) {
  return read(config, '/api/v1/admin/warm-pools', warmPoolList, options);
}

export interface WarmPoolWriteOptions extends OperationOptions {
  readonly idempotencyKey?: string;
}

function keyHeaders(key: string) {
  if (typeof key !== 'string' || !/^[\x21-\x7e]{1,128}$/.test(key))
    throw new ValidationError('a valid Idempotency-Key is required');
  return { 'Idempotency-Key': key };
}

export function configureWarmPool(
  config: ResolvedConfig,
  body: ConfigureWarmPoolBody,
  options: OperationOptions & { readonly idempotencyKey: string },
) {
  validateWarmPoolTarget(body);
  return read(config, '/api/v1/admin/warm-pools', configuredPool, {
    ...options,
    method: 'POST',
    expectedStatus: [200, 202],
    body,
    headers: keyHeaders(options.idempotencyKey),
  });
}

export function resizeWarmPool(
  config: ResolvedConfig,
  id: string,
  body: ResizeWarmPoolBody,
  options: WarmPoolWriteOptions = {},
) {
  validateWarmPoolTarget(body);
  return read(config, `/api/v1/admin/warm-pools/${segment(id)}`, identity(warmPoolView, id), {
    ...options,
    method: 'PUT',
    headers: options.idempotencyKey === undefined ? undefined : keyHeaders(options.idempotencyKey),
    expectedStatus: [200, 202],
    body,
  });
}

export function reconcileWarmPool(
  config: ResolvedConfig,
  id: string,
  body: ReconcileWarmPoolBody,
  options: WarmPoolWriteOptions = {},
) {
  validateWarmPoolRevision(body);
  return read(
    config,
    `/api/v1/admin/warm-pools/${segment(id)}/reconcile`,
    identity(warmPoolView, id),
    {
      ...options,
      method: 'POST',
      headers:
        options.idempotencyKey === undefined ? undefined : keyHeaders(options.idempotencyKey),
      expectedStatus: [200, 202],
      body,
    },
  );
}
