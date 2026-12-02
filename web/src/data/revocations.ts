import { skipToken, useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import type { ResourceViewsClient } from '../resources/client';
import type { RevocationEvidence, RevocationScope } from '../resources/revocationEvidence';
import { observeRevocationEffects } from '../resources/revocationObservation';
import { useQuerySession } from './queryIdentity';
import { resourceScopeId, useResourceQueryClient } from './resourceQuery';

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
