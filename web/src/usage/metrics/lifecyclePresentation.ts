import type { UsageMetricLifecycle, UsageMetricRow, UsageMetricStatus } from '@cma/client';
import {
  sandboxStatusPresentation,
  type SandboxStatusObservation,
} from '../../sandbox/presentation';
import type { StatusTone } from '../../vocabulary/status';

const TRANSITIONAL_STATUSES: ReadonlySet<UsageMetricStatus> = new Set([
  'provisioning',
  'installing',
  'pausing',
  'reviving',
  'credential_rotating',
  'rotating',
  'retiring',
]);

const UNAVAILABLE_NOTICE = 'Current lifecycle status could not be verified.';
const STALE_NOTICE =
  'Lifecycle status is from an earlier snapshot. Refresh to verify current state.';
const PARKED_RUNTIME_UPDATE_NOTICE = 'A runtime update did not finish and needs attention.';

export interface UsageRowStatusPresentation {
  readonly status?: UsageMetricStatus;
  readonly group:
    'live' | 'paused' | 'needs_attention' | 'changing' | 'deleting' | 'hidden' | 'unavailable';
  readonly label: string;
  readonly tone: StatusTone;
  readonly available: boolean;
  readonly stale: boolean;
  readonly detailNotice?: string;
}

function buildAuthoritativeObservation(
  status: UsageMetricStatus,
  lifecycle: UsageMetricLifecycle,
): SandboxStatusObservation {
  if (lifecycle.parked_runtime_update === true) {
    const purpose =
      lifecycle.operation_purpose === 'revive' ||
      (lifecycle.operation_purpose === undefined && status === 'reviving')
        ? 'revive'
        : 'image_rotation';
    return {
      status,
      lifecycle: {
        operation: { purpose, startedAt: 'observed' },
        result: {
          state: 'failed',
          code: 'runtime_update_parked',
          startedAt: 'observed',
          continuing: false,
          actions: ['observe'],
        },
      },
    };
  }
  if (lifecycle.operation_purpose !== undefined) {
    return {
      status,
      lifecycle: { operation: { purpose: lifecycle.operation_purpose } },
    };
  }
  return { status };
}

function unavailablePresentation(): UsageRowStatusPresentation {
  return {
    group: 'unavailable',
    label: 'Status unavailable',
    tone: 'muted',
    available: false,
    stale: false,
    detailNotice: UNAVAILABLE_NOTICE,
  };
}

/**
 * Derive Usage row status through the shared sandbox presentation contract.
 * Never claim an active transition when lifecycle evidence is unavailable or stale.
 */
export function usageRowStatusPresentation(
  row: UsageMetricRow,
  options?: { readonly reportStale?: boolean },
): UsageRowStatusPresentation {
  const { lifecycle } = row;
  if (lifecycle?.availability === 'unavailable') return unavailablePresentation();
  if (lifecycle?.availability === 'authoritative') {
    const status = lifecycle.status ?? row.status;
    const base = sandboxStatusPresentation(buildAuthoritativeObservation(status, lifecycle));
    if (options?.reportStale && base.group === 'changing') {
      return {
        ...base,
        label: 'Status stale',
        tone: 'warning',
        available: true,
        stale: true,
        detailNotice: STALE_NOTICE,
      };
    }
    return {
      ...base,
      available: true,
      stale: false,
      ...(base.label === 'Runtime update needs attention'
        ? { detailNotice: PARKED_RUNTIME_UPDATE_NOTICE }
        : {}),
    };
  }
  if (TRANSITIONAL_STATUSES.has(row.status)) return unavailablePresentation();
  return {
    ...sandboxStatusPresentation({ status: row.status }),
    available: true,
    stale: false,
  };
}
