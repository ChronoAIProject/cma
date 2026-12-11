import { hashKey, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useState } from 'react';
import { ApiError } from '@cma/client';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import { observeAuthority, type Observation } from './authorizedObservation';
import { retryFloor } from './authorizedRetry';
import { useQuerySession } from './queryIdentity';
import { queryReadRuntime } from './readRuntime';
import { scheduledReadKey } from './readIdentity';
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
  const scheduled = useScheduledRead<Observation<Value>>(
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
          retryWhen,
          authority: resourceClass === 'authority',
        });
        active.throwIfAborted();
        if (value.kind === 'failure') {
          const status = value.error.httpStatus;
          if (status === 401 || status === 403 || status === 404)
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
  const active = scheduled.observation;
  const observation = active.kind === 'ready' ? active.result.value : undefined;
  const refusal =
    active.kind === 'error'
      ? client.getQueryState(scheduledReadKey(readIdentity))?.error
      : undefined;
  const retained = observation?.kind === 'failure' ? observation.retained : observation;
  const [, renderAtExpiry] = useState(0);
  useEffect(() => {
    if (!retained || !Number.isFinite(retained.deadline)) return;
    let timer: ReturnType<typeof setTimeout>;
    const deadline = retained.deadline;
    function expire() {
      const remaining = deadline - Date.now();
      if (remaining > 0) timer = setTimeout(expire, remaining);
      else renderAtExpiry((tick) => tick + 1);
    }
    timer = setTimeout(expire, Math.max(0, retained.deadline - Date.now()));
    return () => clearTimeout(timer);
  }, [retained]);
  const fetching = active.kind === 'ready' && active.refreshing;
  const state =
    refusal instanceof AuthorizationRefusal
      ? refusal.projection
      : project(observation, retainStale, fetching);
  const { refresh: refreshScheduled } = scheduled;
  const refresh = useCallback(
    (reason: RefreshReason) => {
      if (!enabled || (retryFloor(client, retryScope)?.retryAt ?? 0) > Date.now()) return;
      refreshScheduled(reason);
    },
    [client, enabled, retryScope, refreshScheduled],
  );
  const reload = useCallback(() => refresh('user'), [refresh]);
  const refreshing = state.status === 'ready' && fetching;
  const retrying = observation?.kind === 'failure' && state.status === 'error' && fetching;
  return { state, reload, refresh, refreshing, retrying };
}

function project<Value>(
  observation: Observation<Value> | undefined,
  retainStale: boolean | undefined,
  refreshing: boolean,
): AuthorizedRead<Value> {
  if (!observation) return { status: 'loading' };
  if (observation.kind === 'authorized')
    return observation.deadline > Date.now()
      ? {
          status: 'ready',
          value: observation.value,
          ...(retainStale && refreshing ? { stale: true } : {}),
        }
      : { status: 'loading' };
  const { error, retained } = observation;
  return retainStale && retained && retained.deadline > Date.now()
    ? {
        status: 'ready',
        value: retained.value,
        stale: true,
        refreshError: error.message,
        retainedUntil: retained.deadline,
        retryAt: error.retryAt,
      }
    : error;
}
