import { describe, expect, it } from 'vitest';
import type { UsageMetricLifecycle, UsageMetricRow, UsageMetricStatus } from '@cma/client';
import { metricRow } from './fixtures.test-support';
import { usageRowStatusPresentation } from './lifecyclePresentation';

function rowWith(status: UsageMetricStatus, lifecycle?: UsageMetricLifecycle): UsageMetricRow {
  return {
    ...metricRow,
    status,
    ...(lifecycle === undefined ? {} : { lifecycle }),
  };
}

describe('usageRowStatusPresentation', () => {
  it('maps parked image_rotation and parked revive to Runtime update needs attention', () => {
    const parkedRotation = usageRowStatusPresentation(
      rowWith('rotating', {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: true,
      }),
    );
    expect(parkedRotation).toMatchObject({
      status: 'rotating',
      group: 'needs_attention',
      label: 'Runtime update needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
    expect(parkedRotation.label).not.toBe('Updating runtime');
    expect(parkedRotation.detailNotice).toBeTruthy();

    const parkedRevive = usageRowStatusPresentation(
      rowWith('reviving', {
        availability: 'authoritative',
        status: 'reviving',
        operation_purpose: 'revive',
        parked_runtime_update: true,
      }),
    );
    expect(parkedRevive).toMatchObject({
      status: 'reviving',
      group: 'needs_attention',
      label: 'Runtime update needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
    expect(parkedRevive.detailNotice).toBeTruthy();
  });

  it('prefers authoritative lifecycle status over stale snapshot status', () => {
    const recovered = usageRowStatusPresentation(
      rowWith('rotating', {
        availability: 'authoritative',
        status: 'active',
      }),
    );
    expect(recovered).toMatchObject({
      status: 'active',
      group: 'live',
      label: 'Live',
      tone: 'neutral',
      available: true,
      stale: false,
    });

    const parkedOverActive = usageRowStatusPresentation(
      rowWith('active', {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: true,
      }),
    );
    expect(parkedOverActive).toMatchObject({
      status: 'rotating',
      group: 'needs_attention',
      label: 'Runtime update needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
  });

  it('shows Updating runtime only for fresh authoritative active updates', () => {
    const activeUpdate = usageRowStatusPresentation(
      rowWith('rotating', {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: false,
      }),
    );
    expect(activeUpdate).toMatchObject({
      status: 'rotating',
      group: 'changing',
      label: 'Updating runtime',
      tone: 'active',
      available: true,
      stale: false,
    });
    expect(activeUpdate.detailNotice).toBeUndefined();
  });

  it('shows Needs attention for terminal failed rows', () => {
    const failed = usageRowStatusPresentation(
      rowWith('failed', {
        availability: 'authoritative',
        status: 'failed',
      }),
    );
    expect(failed).toMatchObject({
      status: 'failed',
      group: 'needs_attention',
      label: 'Needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
  });

  it('returns Status unavailable when authoritative lifecycle is unavailable', () => {
    for (const status of ['rotating', 'reviving', 'active', 'failed'] as const) {
      const presentation = usageRowStatusPresentation(
        rowWith(status, { availability: 'unavailable' }),
      );
      expect(presentation).toEqual({
        group: 'unavailable',
        label: 'Status unavailable',
        tone: 'muted',
        available: false,
        stale: false,
        detailNotice: 'Current lifecycle status could not be verified.',
      });
    }
  });

  it.each([
    'provisioning',
    'installing',
    'pausing',
    'reviving',
    'credential_rotating',
    'rotating',
    'retiring',
  ] as const)(
    'returns Status unavailable when lifecycle is omitted for transitional status %s',
    (status) => {
      const presentation = usageRowStatusPresentation(rowWith(status));
      expect(presentation).toEqual({
        group: 'unavailable',
        label: 'Status unavailable',
        tone: 'muted',
        available: false,
        stale: false,
        detailNotice: 'Current lifecycle status could not be verified.',
      });
    },
  );

  it.each([
    ['active', 'Live', 'neutral', 'live'],
    ['paused', 'Paused', 'muted', 'paused'],
    ['failed', 'Needs attention', 'error', 'needs_attention'],
    ['retired', 'Deleted', 'muted', 'hidden'],
  ] as const)(
    'keeps settled status %s readable when lifecycle is omitted on older servers',
    (status, label, tone, group) => {
      expect(usageRowStatusPresentation(rowWith(status))).toMatchObject({
        status,
        group,
        label,
        tone,
        available: true,
        stale: false,
      });
    },
  );

  it('downgrades stale active transitions to Status stale while preserving settled states', () => {
    const staleUpdate = usageRowStatusPresentation(
      rowWith('rotating', {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: false,
      }),
      { reportStale: true },
    );
    expect(staleUpdate).toMatchObject({
      status: 'rotating',
      group: 'changing',
      label: 'Status stale',
      tone: 'warning',
      available: true,
      stale: true,
      detailNotice:
        'Lifecycle status is from an earlier snapshot. Refresh to verify current state.',
    });

    const staleParked = usageRowStatusPresentation(
      rowWith('rotating', {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: true,
      }),
      { reportStale: true },
    );
    expect(staleParked.label).toBe('Runtime update needs attention');
    expect(staleParked.stale).toBe(false);

    const staleActive = usageRowStatusPresentation(
      rowWith('active', { availability: 'authoritative', status: 'active' }),
      { reportStale: true },
    );
    expect(staleActive.label).toBe('Live');
    expect(staleActive.stale).toBe(false);
  });
});
