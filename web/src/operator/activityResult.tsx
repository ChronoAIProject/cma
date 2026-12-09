import type { ActivitySummary } from '@cma/client';
import { Badge } from '../ui/Badge';
import type { StatusTone } from '../vocabulary/status';

// A refusal is the platform declining as designed; a failure is something broken.
export const OUTCOMES = {
  succeeded: { label: 'Succeeded', tone: 'neutral' },
  refused: { label: 'Refused', tone: 'warning' },
  failed: { label: 'Failed', tone: 'error' },
} as const satisfies Record<
  ActivitySummary['outcome']['status'],
  { readonly label: string; readonly tone: StatusTone }
>;

function requestResult(row: ActivitySummary) {
  if ('code' in row.outcome && row.outcome.code === 'outcome_unconfirmed') {
    return { label: 'Result unconfirmed', tone: 'warning' } as const;
  }
  if (row.outcome.status === 'succeeded' && row.http_status === 202) {
    return { label: 'Accepted', tone: 'neutral', detail: 'Work completion unconfirmed' } as const;
  }
  return OUTCOMES[row.outcome.status];
}

export function ActivityResultCell({ row }: { readonly row: ActivitySummary }) {
  const result = requestResult(row);
  return (
    <>
      <Badge tone={result.tone}>{result.label}</Badge>
      {'detail' in result ? <div>{result.detail}</div> : null}
    </>
  );
}
