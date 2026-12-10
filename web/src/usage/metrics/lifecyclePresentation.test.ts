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
  it('maps parked image_rotation and parked revive to Update needs attention', () => {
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
      label: 'Update needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
    expect(parkedRotation.label).not.toBe('Updating environment');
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
      label: 'Update needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
    expect(parkedRevive.detailNotice).toBeTruthy();
  });

  it.each(['active', 'paused'] as const)(
    'keeps a settled parked %s update in attention',
    (status) => {
      const parked = {
        availability: 'authoritative',
        status,
        parked_runtime_update: true,
      } as const;
      expect(usageRowStatusPresentation(rowWith(status, parked))).toMatchObject({
        group: 'needs_attention',
        label: 'Update needs attention',
        tone: 'error',
      });
      expect(
        usageRowStatusPresentation(
          rowWith(status, {
            ...parked,
            operation_purpose: 'revive',
          }),
        ),
      ).toMatchObject({ group: 'changing', label: 'Resuming environment', tone: 'active' });
    },
  );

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
      label: 'Running',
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
      label: 'Update needs attention',
      tone: 'error',
      available: true,
      stale: false,
    });
  });

  it('shows Updating environment only for fresh authoritative active updates', () => {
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
      label: 'Updating environment',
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
        detailNotice: 'We couldn’t confirm the environment’s status. Refresh to check again.',
      });
    }
  });

  it.each(['provisioning', 'pausing', 'reviving', 'rotating', 'retiring'] as const)(
    'returns Status unavailable when lifecycle is omitted for transitional status %s',
    (status) => {
      const presentation = usageRowStatusPresentation(rowWith(status));
      expect(presentation).toEqual({
        group: 'unavailable',
        label: 'Status unavailable',
        tone: 'muted',
        available: false,
        stale: false,
        detailNotice: 'We couldn’t confirm the environment’s status. Refresh to check again.',
      });
    },
  );

  it.each([
    ['active', 'Running', 'neutral', 'live'],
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

  it('downgrades stale active transitions to Last known status while preserving settled states', () => {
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
      label: 'Last known status',
      tone: 'warning',
      available: true,
      stale: true,
      detailNotice: 'This is the last confirmed status. Refresh to check again.',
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
    expect(staleParked.label).toBe('Update needs attention');
    expect(staleParked.stale).toBe(false);

    const staleActive = usageRowStatusPresentation(
      rowWith('active', { availability: 'authoritative', status: 'active' }),
      { reportStale: true },
    );
    expect(staleActive.label).toBe('Running');
    expect(staleActive.stale).toBe(false);
  });
});
