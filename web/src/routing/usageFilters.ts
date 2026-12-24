import type { UsageMetricSort, UsageMetricStatus } from '@cma/client';
import { choice, text } from './search';

export const usageStatuses = [
  'provisioning',
  'active',
  'pausing',
  'paused',
  'reviving',
  'rotating',
  'failed',
  'retiring',
  'retired',
] as const satisfies readonly UsageMetricStatus[];

const accountSorts = [
  'name',
  'status',
  'cpu_mean_cores',
  'memory_mean_bytes',
  'disk_latest_bytes',
  'allocated_cpu_core_hours',
  'allocated_memory_gib_hours',
  'allocated_disk_gib_hours',
] as const satisfies readonly UsageMetricSort[];

/** The filters of a usage report. The first choice of each is the default. */
export const accountUsageFilters = {
  range: choice('24h', '1h', '7d', '30d', 'custom'),
  from: text(255),
  to: text(255),
  status: choice('', ...usageStatuses),
  runtime: text(255),
  search: text(255),
  sandbox: text(255),
  agent: text(255),
  sort: choice('last_activity_at', ...accountSorts),
  order: choice('desc', 'asc'),
};

/** Operations reports on every account, so an owner can be chosen and sorted by. */
export const operationsUsageFilters = {
  ...accountUsageFilters,
  owner: text(255),
  sort: choice('last_activity_at', 'owner', ...accountSorts),
};
