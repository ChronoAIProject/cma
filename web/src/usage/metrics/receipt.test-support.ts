import type { UsageReceiptView } from '@cma/client';

export const periodStart = Date.UTC(2026, 0, 1);
export const sandbox = 'sbx_00000000000000000000000000000001';
export const originalEvidence = { evidence_id: 'a'.repeat(64), evidence_sha256: 'b'.repeat(64) };
const large = { numerator: '9007199254740993', denominator: '1' };
const zero = { numerator: '0', denominator: '1' };
const estimated = { numerator: '1', denominator: '3' };
const defaults = {
  from_ms: periodStart,
  to_ms: periodStart + 20_000,
  measured_quantity: null,
  estimated_quantity: null,
  allocation_cap: large,
  expected_ms: 20_000,
  derivation: null,
  reason: null,
} as const;
export const correctedView = {
  schema_version: 1,
  receipt: {
    source_kind: 'measured_evidence',
    coverage_basis: 'wall_time_ms',
    sandbox_id: sandbox,
    owner_id: 'fixture-owner',
    evidence_id: 'c'.repeat(64),
    evidence_sha256: 'd'.repeat(64),
    from_ms: periodStart,
    to_ms: periodStart + 60_000,
    source_cutoff_ms: periodStart + 120_000,
    revision: 2,
    correction_of: originalEvidence,
    metric_definition_version: 1,
    metrics: [
      {
        metric_code: 'cma.sandbox.cpu.runtime_core_seconds',
        unit: 'core_seconds',
        measured_quantity: zero,
        estimated_quantity: estimated,
        known_subtotal: estimated,
        complete_quantity: null,
        coverage: {
          expected_ms: 60_000,
          measured_ms: 20_000,
          estimated_ms: 20_000,
          pending_ms: 20_000,
          unmapped_ms: 0,
          not_running_ms: 0,
          not_allocated_ms: 0,
        },
        intervals: [
          {
            ...defaults,
            measurement_status: 'measured',
            measured_quantity: zero,
            derivation: 'counter_delta',
          },
          {
            ...defaults,
            from_ms: periodStart + 20_000,
            to_ms: periodStart + 40_000,
            measurement_status: 'estimated',
            estimated_quantity: estimated,
            derivation: 'neighboring_rates',
          },
          {
            ...defaults,
            from_ms: periodStart + 40_000,
            to_ms: periodStart + 60_000,
            measurement_status: 'pending',
            reason: 'no_observation',
          },
        ],
      },
    ],
  },
} satisfies UsageReceiptView;
