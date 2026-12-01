import type { UsageMetricLifecycle, UsageMetricRow, UsageMetricStatus } from '@cma/client';
import { sandboxStatusPresentation } from '../../sandbox/presentation';
import type { StatusTone } from '../../vocabulary/status';

const TRANSITIONAL_STATUSES: ReadonlySet<UsageMetricStatus> = new Set([
  'provisioning',
  'pausing',
  'reviving',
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

const operationStatus = {
  pause: 'pausing',
  revive: 'reviving',
  image_rotation: 'rotating',
} as const;

function authoritativeStatus(status: UsageMetricStatus, lifecycle: UsageMetricLifecycle) {
  const purpose = lifecycle.operation_purpose;
  return purpose === undefined ||
    status === 'failed' ||
    status === 'retiring' ||
    status === 'retired'
    ? status
    : operationStatus[purpose];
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
    const status = authoritativeStatus(lifecycle.status ?? row.status, lifecycle);
    if (
      lifecycle.parked_runtime_update === true &&
      (status === 'rotating' || status === 'reviving')
    )
      return {
        status,
        group: 'needs_attention',
        label: 'Runtime update needs attention',
        tone: 'error',
        available: true,
        stale: false,
        detailNotice: PARKED_RUNTIME_UPDATE_NOTICE,
      };
    const base = sandboxStatusPresentation({ status });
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
    };
  }
  if (TRANSITIONAL_STATUSES.has(row.status)) return unavailablePresentation();
  return {
    ...sandboxStatusPresentation({ status: row.status }),
    available: true,
    stale: false,
  };
}
