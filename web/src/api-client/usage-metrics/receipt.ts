import type { ResolvedConfig } from '../config.js';
import { ApiError, ProtocolError, ValidationError } from '../errors.js';
import type { OperationOptions } from '../http.js';
import { query, read, segment } from '../resources.js';
import {
  array,
  enumeration,
  integer,
  nullable,
  object,
  positiveInteger,
  text,
  type Output,
} from '../schema.js';

const decimal = (value: unknown) => {
  const parsed = text(value);
  if (!/^(0|[1-9][0-9]{0,399})$/.test(parsed)) throw new ProtocolError('invalid exact quantity');
  return parsed;
};
const exact = object({
  numerator: decimal,
  denominator: (value) => {
    const parsed = decimal(value);
    if (parsed === '0') throw new ProtocolError('invalid exact quantity denominator');
    return parsed;
  },
});
const timestamp = (value: unknown) => {
  const parsed = integer(value);
  if (parsed > 8_640_000_000_000_000) throw new ProtocolError('invalid receipt timestamp');
  return parsed;
};
const digest = (value: unknown) => {
  const parsed = text(value);
  if (!/^[a-f0-9]{64}$/.test(parsed)) throw new ProtocolError('invalid evidence digest');
  return parsed;
};
const reference = {
  evidence_id: digest,
  evidence_sha256: digest,
};
const correctionReference = object(reference);
const interval = object({
  from_ms: timestamp,
  to_ms: timestamp,
  expected_ms: integer,
  measurement_status: enumeration(
    'measured',
    'estimated',
    'pending',
    'unmapped',
    'not_running',
    'not_allocated',
  ),
  measured_quantity: nullable(exact),
  estimated_quantity: nullable(exact),
  allocation_cap: nullable(exact),
  derivation: nullable(
    enumeration('counter_delta', 'proportional_counter_delta', 'left_hold', 'neighboring_rates'),
  ),
  reason: nullable(
    enumeration(
      'missing_allocation',
      'no_observation',
      'no_usable_pvc_sample',
      'attribution_unresolved',
      'counter_reset',
      'precision',
      'sampling_gap',
      'multiple_physical_series',
    ),
  ),
});
const metric = object({
  metric_code: text,
  unit: enumeration('core_seconds', 'byte_milliseconds'),
  measured_quantity: nullable(exact),
  estimated_quantity: nullable(exact),
  known_subtotal: nullable(exact),
  complete_quantity: nullable(exact),
  coverage: object({
    expected_ms: integer,
    measured_ms: integer,
    estimated_ms: integer,
    pending_ms: integer,
    unmapped_ms: integer,
    not_running_ms: integer,
    not_allocated_ms: integer,
  }),
  intervals: array(interval),
});
const receipt = object({
  ...reference,
  source_kind: enumeration('measured_evidence'),
  coverage_basis: enumeration('wall_time_ms'),
  sandbox_id: text,
  owner_id: text,
  from_ms: timestamp,
  to_ms: timestamp,
  source_cutoff_ms: timestamp,
  revision: positiveInteger,
  correction_of: nullable(correctionReference),
  metric_definition_version: positiveInteger,
  metrics: array(metric),
});
const view = object({ schema_version: integer, receipt: nullable(receipt) });

export type UsageReceiptView = Output<typeof view>;
export type UsageReceipt = Output<typeof receipt>;
export interface UsageReceiptQuery extends OperationOptions {
  readonly atMs: number;
  readonly revision?: number;
  readonly expectedEvidence?: Output<typeof correctionReference>;
}

export async function readReceipt(
  config: ResolvedConfig,
  admin: boolean,
  sandbox: string,
  options: UsageReceiptQuery,
): Promise<UsageReceiptView | undefined> {
  if (
    !Number.isSafeInteger(options.atMs) ||
    options.atMs < 0 ||
    options.atMs > 8_640_000_000_000_000
  )
    throw new ValidationError('invalid usage receipt timestamp');
  try {
    return await read(
      config,
      query(
        `/api/v1/${admin ? 'admin/' : ''}usage/metrics/receipts/sandboxes/${segment(sandbox)}`,
        {
          at_ms: options.atMs,
          revision: options.revision,
        },
      ),
      (raw) => {
        const result = view(raw);
        const item = result.receipt;
        const expected = options.expectedEvidence;
        if (
          result.schema_version !== 1 ||
          (item !== null &&
            (item.sandbox_id !== sandbox ||
              !(item.from_ms <= options.atMs && options.atMs < item.to_ms) ||
              item.source_cutoff_ms < item.to_ms ||
              (options.revision !== undefined && item.revision !== options.revision) ||
              (item.revision === 1) !== (item.correction_of === null) ||
              (expected !== undefined &&
                (item.evidence_id !== expected.evidence_id ||
                  item.evidence_sha256 !== expected.evidence_sha256))))
        )
          throw new ProtocolError('usage receipt identity did not match');
        return result;
      },
      options,
    );
  } catch (error) {
    if (
      error instanceof ApiError &&
      error.status === 501 &&
      error.code === 'usage_receipts_disabled'
    )
      return undefined;
    throw error;
  }
}
