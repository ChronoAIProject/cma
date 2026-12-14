import { hashKey, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { ApiError } from '@cma/client';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import {
  observeAuthority,
  projectAuthorizedRead,
  useReadLease,
  type Observation,
} from './authorizedObservation';
import { retryFloor } from './authorizedRetry';
import { useQuerySession } from './queryIdentity';
import { queryReadRuntime } from './readRuntime';
import { scheduledReadKey } from './readIdentity';
import { hierarchyFailureDelay, readIsDenied } from './readPolicy';
import { classifyReadFailure } from './readFailure';
import {
  useScheduledRead,
  type ReadClass,
  type ReadDescriptor,
  type ReadIdentity,
  type RefreshReason,
} from './readScheduler';

export interface AuthorizedIdentity {
  readonly userId: string;
  readonly authEpoch: number;
}

interface Options<Value> {
  readonly identity: AuthorizedIdentity | undefined;
  /** A retry group can span several readers of the same authority. */
  readonly retryKey?: Options<Value>['key'];
  /** Include every resource and request input that changes the reader's result. */
  readonly key: readonly (string | number | boolean | null)[];
  readonly read: ((signal: AbortSignal) => Promise<AuthorizedValue<Value>>) | undefined;
  readonly retainStale?: boolean;
  readonly resourceClass?: ReadClass;
  readonly activity?: ReadDescriptor<Value>['activity'];
  readonly retryWhen?: Parameters<typeof observeAuthority<Value>>[0]['retryWhen'];
}

type Denied = Extract<AuthorizedRead<never>, { status: 'error' }>;

class AuthorizationRefusal extends ApiError {
  constructor(
    status: number,
    readonly projection: Denied,
  ) {
    super(status, projection.message);
  }
}

function nextCheck<Value>(value: Observation<Value>, resourceClass: ReadClass) {
  if (value.kind === 'authorized') return Math.min(value.refreshAt ?? Infinity, value.deadline);
  if (resourceClass === 'hierarchy') {
    const now = Date.now();
    const delay = hierarchyFailureDelay(value.error, now);
    return delay === false ? undefined : now + delay;
  }
  return (
    value.error.retryAt ??
    (resourceClass === 'lifecycle' && value.error.transient ? Date.now() + 30_000 : undefined)
  );
}

export function useAuthorizedQuery<Value>(
  {
    identity,
    key,
    read,
    retainStale,
    retryWhen,
    retryKey,
    resourceClass = 'authority',
    activity = 'idle',
  }: Options<Value>,
  queryClient?: QueryClient,
) {
  const client = useQueryClient(queryClient);
  const runtime = queryReadRuntime(client);
  const session = useQuerySession();
  const enabled =
    identity !== undefined &&
    read !== undefined &&
    session.ready &&
    (session.subject === undefined ||
      (identity.userId === session.subject && identity.authEpoch === session.epoch));
  const readIdentity: ReadIdentity = [
    identity?.userId ?? null,
    identity?.authEpoch ?? 0,
    'manager',
    'resource',
    String(key[0] ?? ''),
    'read',
    ...key.slice(1),
  ];
  const retryScope = hashKey([identity?.userId, identity?.authEpoch, ...(retryKey ?? key)]);
  const { observation: active, refresh: refreshScheduled } = useScheduledRead<Observation<Value>>(
    {
      identity: readIdentity,
      resourceClass,
      activity,
      enabled,
      forgetOnDispose: true,
      read: async (signal, _publish, previous, prior) => {
        if (!read) throw new DOMException('Read unavailable', 'AbortError');
        const active = session.signal ? AbortSignal.any([signal, session.signal]) : signal;
        const value = await observeAuthority({
          read,
          signal: active,
          previous: previous?.value,
          retry: { client, scope: retryScope },
          retryWhen:
            resourceClass === 'hierarchy'
              ? (error) =>
                  (error.retryAfterMs !== undefined &&
                    classifyReadFailure(error) === 'temporary') ||
                  retryWhen?.(error) === true
              : retryWhen,
          authority: resourceClass === 'authority',
        });
        active.throwIfAborted();
        if (value.kind === 'failure') {
          const status = value.error.httpStatus;
          if (status !== undefined && (readIsDenied(status) || status === 410))
            throw new AuthorizationRefusal(status, value.error);
          if (
            (value.error.transient || (status !== undefined && status >= 500)) &&
            prior instanceof AuthorizationRefusal
          )
            throw prior;
        }
        return { value, refreshAt: nextCheck(value, resourceClass) };
      },
    },
    runtime,
  );
  const observation = active.kind === 'ready' ? active.result.value : undefined;
  const queryKey = scheduledReadKey(readIdentity);
  const query = client.getQueryCache().find({ queryKey, exact: true });
  const rechecking = active.kind === 'pending' ? active.rechecking : undefined;
  const refusal = active.kind === 'error' ? query?.state.error : rechecking;
  const retained = observation?.kind === 'failure' ? observation.retained : observation;
  const leaseLive = useReadLease(retained?.deadline);
  const fetching = active.kind === 'ready' && active.refreshing;
  const state =
    refusal instanceof AuthorizationRefusal
      ? refusal.projection
      : projectAuthorizedRead(observation, retainStale, fetching);
  const refresh = useCallback(
    (reason: RefreshReason) => {
      if (!enabled || (retryFloor(client, retryScope)?.retryAt ?? 0) > Date.now()) return;
      refreshScheduled(reason);
    },
    [client, enabled, retryScope, refreshScheduled],
  );
  const reload = useCallback(() => refresh('user'), [refresh]);
  const withdrawAndReload = useCallback(() => {
    if (!enabled || session.signal?.aborted) return;
    query?.reset();
    reload();
  }, [enabled, query, reload, session.signal]);
  const refreshing = state.status === 'ready' && fetching;
  const retrying = state.status === 'error' && (fetching || rechecking !== undefined);
  const leaseUntil = state.status === 'ready' ? retained?.deadline : undefined;
  const leaseExpired = retained !== undefined && !leaseLive;
  return {
    state,
    reload,
    withdrawAndReload,
    refresh,
    refreshing,
    retrying,
    leaseUntil,
    leaseExpired,
  };
}
