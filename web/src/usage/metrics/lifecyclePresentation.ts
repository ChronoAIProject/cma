import type { UsageMetricLifecycle, UsageMetricRow, UsageMetricStatus } from '@cma/client';
import { sandboxStatusPresentation } from '../../sandbox/presentation';
import {
  environmentOperationWord,
  environmentStatusWord,
  sandboxProgressCopy,
} from '../../vocabulary/sandboxProgress';
import type { StatusTone } from '../../vocabulary/status';

const TRANSITIONAL_STATUSES: ReadonlySet<UsageMetricStatus> = new Set([
  'provisioning',
  'pausing',
  'reviving',
  'rotating',
  'retiring',
]);

const UNAVAILABLE_NOTICE = 'We couldn’t confirm the environment’s status. Refresh to check again.';
const STALE_NOTICE = 'This is the last confirmed status. Refresh to check again.';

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
  pause: ['pausing', 'pause_sandbox'],
  revive: ['reviving', 'revive_sandbox'],
  image_rotation: ['rotating', 'update_sandbox_image'],
} as const;

function authoritativeStatus(status: UsageMetricStatus, lifecycle: UsageMetricLifecycle) {
  const purpose = lifecycle.operation_purpose;
  return purpose === undefined ||
    status === 'failed' ||
    status === 'retiring' ||
    status === 'retired'
    ? status
    : operationStatus[purpose][0];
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
    const reportedStatus = lifecycle.status ?? row.status;
    const status = authoritativeStatus(reportedStatus, lifecycle);
    const purpose = lifecycle.operation_purpose;
    if (
      lifecycle.parked_runtime_update === true &&
      (reportedStatus === 'rotating' ||
        reportedStatus === 'reviving' ||
        (purpose === undefined && (status === 'active' || status === 'paused')))
    )
      return {
        status,
        group: 'needs_attention',
        label: sandboxProgressCopy.parkedStage,
        tone: 'error',
        available: true,
        stale: false,
        detailNotice: sandboxProgressCopy.parked,
      };
    const base = sandboxStatusPresentation({ status });
    if (options?.reportStale && base.group === 'changing') {
      return {
        ...base,
        label: 'Last known status',
        tone: 'warning',
        available: true,
        stale: true,
        detailNotice: STALE_NOTICE,
      };
    }
    return {
      ...base,
      label:
        purpose !== undefined && base.group === 'changing'
          ? environmentOperationWord(operationStatus[purpose][1])
          : environmentStatusWord(status),
      available: true,
      stale: false,
    };
  }
  if (TRANSITIONAL_STATUSES.has(row.status)) return unavailablePresentation();
  return {
    ...sandboxStatusPresentation({ status: row.status }),
    label: environmentStatusWord(row.status),
    available: true,
    stale: false,
  };
}
