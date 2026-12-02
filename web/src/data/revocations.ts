import { skipToken, useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import type { ResourceViewsClient } from '../resources/client';
import type { RevocationEvidence, RevocationScope } from '../resources/revocationEvidence';
import type { RevocationIntent } from '../resources/revocationIntent';
import type { RetainedShareChange } from '../resources/retainedShareChange';
import {
  observePendingRevocation,
  observeRevocationEffects,
} from '../resources/revocationObservation';
import { useQuerySession } from './queryIdentity';
import { resourceScopeId, useResourceQueryClient } from './resourceQuery';

export function usePendingRevocationQuery(
  source: ResourceViewsClient,
  owner: string | undefined,
  target: Omit<RevocationScope, 'owner'>,
  intent: RevocationIntent,
  expected?: RetainedShareChange,
) {
  const client = useResourceQueryClient();
  const { subject, epoch, signal: session, ready } = useQuerySession();
  const observer = useId();
  const enabled =
    ready &&
    (subject === undefined || subject === owner) &&
    Boolean(intent.operation && source.resourceRevocations);
  const queryKey = [
    owner,
    epoch,
    'pending-revocation',
    observer,
    resourceScopeId(source),
    resourceScopeId(session),
    target.kind,
    target.id,
    intent.shareId,
    intent.revision,
    intent.operation,
    expected?.organization,
    expected?.mode,
    expected?.revoked,
  ];
  const queryFn = ({ signal }: { readonly signal: AbortSignal }) => {
    if (!owner) throw new Error('The owner identity is unavailable.');
    const current = session ? AbortSignal.any([session, signal]) : signal;
    return observePendingRevocation(source, { ...target, owner }, intent, expected, current);
  };
  const query = useQuery(
    {
      queryKey,
      queryFn: enabled ? queryFn : skipToken,
      retry: false,
      gcTime: 0,
      networkMode: 'always',
      refetchOnReconnect: false,
      refetchOnWindowFocus: false,
      refetchInterval: ({ state }) =>
        state.status === 'success' &&
        state.data?.retained &&
        state.data.status.state !== 'effective'
          ? 2000
          : false,
      refetchIntervalInBackground: true,
    },
    client,
  );
  return {
    result: enabled ? query.data : undefined,
    failed: enabled && query.isError,
    retry: query.refetch,
  };
}

export function useRevocationEffectsQuery(
  source: ResourceViewsClient,
  scope: RevocationScope,
  evidence: RevocationEvidence,
  attempt: number,
) {
  const client = useResourceQueryClient();
  const { subject, epoch, signal: session, ready } = useQuerySession();
  const observer = useId();
  const enabled = ready && (subject === undefined || subject === scope.owner);
  const queryKey = [
    scope.owner,
    epoch,
    'revocation-effects',
    observer,
    resourceScopeId(source),
    resourceScopeId(session),
    scope.kind,
    scope.id,
    evidence,
    attempt,
  ];
  const queryFn = async ({ signal }: { readonly signal: AbortSignal }) => {
    const signals = [signal, AbortSignal.timeout(15_000)];
    if (session) signals.push(session);
    const current = AbortSignal.any(signals);
    await observeRevocationEffects(source, scope, evidence, current);
    current.throwIfAborted();
    return true;
  };
  return useQuery(
    {
      queryKey,
      queryFn: enabled ? queryFn : skipToken,
      retry: false,
      gcTime: 0,
      networkMode: 'always',
      refetchOnReconnect: false,
      refetchOnWindowFocus: false,
    },
    client,
  );
}
