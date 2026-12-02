// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { quantity, row } from '../usage-metrics/schema.js';
import { ProtocolError } from '../errors.js';

const measurement = {
  state: 'ok',
  observed_at: 1_700_000_000,
  source: 'fixture',
  covered_seconds: 60,
  expected_seconds: 60,
  unknown_mapping_seconds: 0,
  coverage_ratio: 1,
  available_from: 1_699_999_940,
  last_observed: 1,
  percent_of_limit: null,
  filesystem_capacity_bytes: null,
  exceeds_capacity: false,
};

const baseRow = {
  sandbox_id: 'sbx-1',
  name: 'Research Sandbox',
  owner: { subject: 'owner-1', display_name: 'Alex Chen' },
  status: 'rotating',
  runtime_version: 'runtime-2',
  agent_count: 1,
  last_activity_at: 1_700_000_000,
  allocation: { cpu_cores: 2, memory_bytes: 1024, disk_bytes: 2048 },
  allocated_period: {
    disk_retained_seconds: 60,
    uptime_seconds: 60,
    cpu_core_hours: 1,
    memory_gib_hours: 1,
    disk_gib_hours: 1,
    complete: true,
    projected_tail_seconds: 0,
    unknown_seconds: 0,
  },
  measured: {
    cpu: { ...measurement, latest_cores: 1, mean_cores: 1, max_cores: 1, observed_core_hours: 1 },
    memory: {
      ...measurement,
      latest_bytes: 512,
      mean_bytes: 512,
      max_bytes: 512,
      observed_gib_hours: 1,
    },
    disk: {
      ...measurement,
      latest_bytes: 512,
      mean_bytes: 512,
      max_bytes: 512,
      observed_gib_hours: 1,
    },
  },
  billing: { basis: 'allocated', status: 'not_integrated', charges: null },
  shared_sandbox_usage: false,
};

describe('measured quantities preserve source precision', () => {
  it('preserves large decimal values and fractional observations', () => {
    expect(quantity('18446744073709551615')).toBe('18446744073709551615');
    expect(quantity('9007199254740992')).toBe('9007199254740992');
    expect(quantity(0.003737125)).toBe(0.003737125);
    expect(quantity(9007199254740991)).toBe(9007199254740991);
  });
  it.each([
    Number.NaN,
    Number.POSITIVE_INFINITY,
    -1,
    9007199254740992,
    '0123',
    '100',
    '-1',
    '1e30',
    null,
  ])('rejects ambiguous quantity %s', (value) => {
    expect(() => quantity(value)).toThrow(ProtocolError);
  });
});

describe('usage metric row lifecycle schema', () => {
  it('parses authoritative parked, authoritative settled, unavailable, and omitted lifecycle', () => {
    const parkedRotation = row({
      ...baseRow,
      lifecycle: {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: true,
      },
    });
    expect(parkedRotation.lifecycle).toEqual({
      availability: 'authoritative',
      status: 'rotating',
      operation_purpose: 'image_rotation',
      parked_runtime_update: true,
    });

    const parkedRevive = row({
      ...baseRow,
      status: 'reviving',
      lifecycle: {
        availability: 'authoritative',
        status: 'reviving',
        operation_purpose: 'revive',
        parked_runtime_update: true,
      },
    });
    expect(parkedRevive.lifecycle?.operation_purpose).toBe('revive');

    const active = row({
      ...baseRow,
      status: 'active',
      lifecycle: { availability: 'authoritative', status: 'active' },
    });
    expect(active.lifecycle).toEqual({ availability: 'authoritative', status: 'active' });

    const retired = row({
      ...baseRow,
      status: 'retired',
      lifecycle: { availability: 'authoritative', status: 'retired' },
    });
    expect(retired.lifecycle).toEqual({ availability: 'authoritative', status: 'retired' });

    const unavailable = row({
      ...baseRow,
      lifecycle: { availability: 'unavailable' },
    });
    expect(unavailable.lifecycle).toEqual({ availability: 'unavailable' });

    const omitted = row(baseRow);
    expect(omitted.lifecycle).toBeUndefined();
  });

  it.each([
    { availability: 'unknown' },
    { availability: 'authoritative', status: 'unknown_status' },
    { availability: 'authoritative', operation_purpose: 'unknown_purpose' },
    { availability: 'authoritative', parked_runtime_update: 'yes' },
    null,
  ])('rejects malformed lifecycle payload %j', (lifecycle) => {
    expect(() => row({ ...baseRow, lifecycle })).toThrow(ProtocolError);
  });
});
