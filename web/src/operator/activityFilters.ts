import type { ActivityAction, ActivityChannel, ActivityResult } from '@cma/client';

export type ActivityFilters = {
  actor: string;
  action: ActivityAction | 'audit' | '';
  channel: ActivityChannel | '';
  result: ActivityResult | '';
  from: string;
  before: string;
};

const INVALID_DATE_RANGE_MESSAGE = 'Recorded from must be earlier than Recorded before.';

export const singaporeTime = (value: string) => {
  if (!value) return undefined;
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value)) return `${value}:00+08:00`;
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/.test(value)) return `${value}+08:00`;
  return undefined;
};

export function activityDateRangeError(from: string, before: string): string | undefined {
  if (!from || !before) return undefined;
  const start = singaporeTime(from);
  const end = singaporeTime(before);
  const startMs = start ? Date.parse(start) : Number.NaN;
  const endMs = end ? Date.parse(end) : Number.NaN;
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs >= endMs) {
    return INVALID_DATE_RANGE_MESSAGE;
  }
  return undefined;
}
