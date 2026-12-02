import { QueryClientContext } from '@tanstack/react-query';
import { useCallback, useContext, useId, useMemo, useState, useSyncExternalStore } from 'react';
import {
  useAuthenticatedSubject,
  useIdentityUncertain,
  useSessionReadSignal,
} from '../auth/context';
import { createQueryClient } from './queryClient';
import { QueryAuthorityEpoch, QueryIdentityReady } from './queryIdentity';
import type { AuthorityRetry } from './authorizedObservation';
import { useAuthorizedQuery } from './useAuthorizedQuery';

const scopes = new WeakMap<object, number>();
let nextScope = 0;

export function resourceScopeId(source: object | undefined) {
  if (!source) return null;
  let id = scopes.get(source);
  if (id === undefined) {
    id = ++nextScope;
    scopes.set(source, id);
  }
  return id;
}

export function useResourceQueryClient() {
  const shared = useContext(QueryClientContext);
  // Standalone resource views already accept an explicit client.
  const [local] = useState(() => (shared ? undefined : createQueryClient()));
  return shared ?? local;
}

export function useResourceAuthority() {
  const subject = useAuthenticatedSubject();
  const session = useSessionReadSignal();
  const uncertain = useIdentityUncertain();
  const ready = useContext(QueryIdentityReady);
  const epoch = useContext(QueryAuthorityEpoch);
  const subscribe = useCallback(
    (notify: () => void) => {
      session?.addEventListener('abort', notify);
      return () => session?.removeEventListener('abort', notify);
    },
    [session],
  );
  const paused = useSyncExternalStore(
    subscribe,
    () => session?.aborted === true,
    () => true,
  );
  return { subject, session, epoch, enabled: ready && !uncertain && !paused };
}

type QueryOptions<Value> = Parameters<typeof useAuthorizedQuery<Value>>[0];

export function useResourceQuery<Value>(
  source: object | undefined,
  options: Omit<QueryOptions<Value>, 'identity' | 'retry' | 'session'> & {
    readonly observerOwned?: boolean;
    readonly retryScope?: object;
  },
) {
  const { subject, session, epoch, enabled } = useResourceAuthority();
  const client = useResourceQueryClient();
  const observer = useId();
  const retryContext = useMemo(
    () => ({ scope: options.retryScope, subject, epoch, session, source }),
    [options.retryScope, subject, epoch, session, source],
  );
  const [retryState, setRetryState] = useState<{
    context: typeof retryContext;
    gate: AuthorityRetry;
  }>(() => ({ context: retryContext, gate: {} }));
  if (retryContext.scope && retryState.context !== retryContext)
    setRetryState({ context: retryContext, gate: {} });
  const retry =
    retryContext.scope && retryState.context === retryContext ? retryState.gate : undefined;
  const identity = enabled ? { userId: subject ?? observer, authEpoch: epoch } : undefined;
  return useAuthorizedQuery(
    {
      ...options,
      key: [
        'resources',
        resourceScopeId(source),
        resourceScopeId(session),
        options.observerOwned ? observer : null,
        ...options.key,
      ],
      identity,
      read: options.read,
      session,
      retry,
    },
    client,
  );
}
