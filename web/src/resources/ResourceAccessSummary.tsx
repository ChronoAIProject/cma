import { useMemo } from 'react';
import type { EffectiveAccess } from '@cma/client';
import type { ResourceViewsClient } from './client';
import { summarizeAccess, type AccessSummaryState } from './accessSummary';
import { useAuthorizedRead } from './useAuthorizedRead';
import './ResourceAccessSummary.css';

const pendingLabel = 'Checking access…';

function summaryText(value: AccessSummaryState | undefined) {
  if (value?.status === 'pending') return pendingLabel;
  if (value?.status === 'ready')
    return `Owner: ${value.summary.owner} · Your access: ${value.summary.role}`;
  return 'Owner: Unavailable · Your access: Unavailable';
}

export function ResourceAccessSummary({
  value,
  className = '',
  compact = false,
}: {
  readonly value?: AccessSummaryState;
  readonly className?: string;
  readonly compact?: boolean;
}) {
  const pending = value?.status === 'pending';
  const text = summaryText(value);
  return (
    <span
      className={`resource-access-summary ${className}`.trim()}
      data-compact={compact || undefined}
      data-pending={pending || undefined}
      aria-busy={pending || undefined}
      title={compact ? text : undefined}
    >
      {text}
    </span>
  );
}

/** Uses the detail view's current policy proof and only authorized organization names. */
export function ResourceAccessDetails({
  client,
  access,
}: {
  readonly client: ResourceViewsClient;
  readonly access: EffectiveAccess;
}) {
  const isOrganization = access.owner?.kind === 'organization';
  const read = useMemo(
    () =>
      !isOrganization
        ? undefined
        : async (signal: AbortSignal) => ({
            value: (await client.resourceAccess.organizations({ signal })).items,
          }),
    [client, isOrganization],
  );
  const names = useAuthorizedRead(read);
  return (
    <ResourceAccessSummary
      value={{
        status: 'ready',
        summary: summarizeAccess(access, names.state.status === 'ready' ? names.state.value : []),
      }}
    />
  );
}
