import { hashKey, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import { observeAuthority, type Observation } from './authorizedObservation';
import { retryFloor } from './authorizedRetry';
import { useQuerySession } from './queryIdentity';
import { queryReadRuntime } from './readRuntime';
import { scheduledReadKey } from './readIdentity';
import {
  watchRead,
  type ReadClass,
  type ReadDescriptor,
  type ReadIdentity,
  type ReadObservation,
  type ReadSubscription,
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

type Sample<Value> = ReadObservation<Observation<Value>>;
type Denied = Extract<AuthorizedRead<never>, { status: 'error' }>;

class AuthorizationRefusal extends ApiError {
  constructor(
    status: number,
    readonly projection: Denied,
  ) {
    super(status, projection.message);
  }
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
  const semantics = hashKey([
    identity?.userId ?? null,
    identity?.authEpoch ?? 0,
    'manager',
    'resource',
    String(key[0] ?? ''),
    'read',
    ...key.slice(1),
  ]);
  const retryScope = hashKey([identity?.userId, identity?.authEpoch, ...(retryKey ?? key)]);
  const latest = useRef({ read, retryWhen, signal: session.signal, enabled });
  useLayoutEffect(() => {
    latest.current = { read, retryWhen, signal: session.signal, enabled };
  }, [read, retryWhen, session.signal, enabled]);

  const manual = useRef<{
    subscription: ReadSubscription<Observation<Value>>;
    queryKey: ReturnType<typeof scheduledReadKey>;
  }>(undefined);
  const [sample, setSample] = useState<{
    semantics: string;
    value: Sample<Value>;
    refusal?: Denied;
  }>();
  useEffect(() => {
    if (!enabled) return;
    const readIdentity = JSON.parse(semantics) as ReadIdentity;
    const queryKey = scheduledReadKey(readIdentity);
    let previous: Observation<Value> | undefined;
    const subscription = watchRead(
      runtime,
      {
        identity: readIdentity,
        resourceClass,
        activity,
        enabled,
        read: async (signal) => {
          const current = latest.current;
          if (!current.read || !current.enabled)
            throw new DOMException('Read unavailable', 'AbortError');
          const active = current.signal ? AbortSignal.any([signal, current.signal]) : signal;
          const value = await observeAuthority({
            read: current.read,
            signal: active,
            previous,
            retry: { client, scope: retryScope },
            retryWhen: current.retryWhen,
            authority: resourceClass === 'authority',
          });
          active.throwIfAborted();
          if (value.kind === 'failure') {
            const status = value.error.httpStatus;
            if (status === 401 || status === 403 || status === 404)
              throw new AuthorizationRefusal(status, value.error);
          }
          return {
            value,
            refreshAt:
              value.kind === 'authorized'
                ? Math.min(value.refreshAt ?? Infinity, value.deadline)
                : value.error.retryAt,
          };
        },
      },
      (value) => {
        const error = value.kind === 'error' ? client.getQueryState(queryKey)?.error : undefined;
        if (value.kind === 'ready') previous = value.result.value;
        else if (error instanceof AuthorizationRefusal) previous = undefined;
        setSample({
          semantics,
          value,
          refusal: error instanceof AuthorizationRefusal ? error.projection : undefined,
        });
      },
    );
    manual.current = { subscription, queryKey };
    return () => {
      manual.current = undefined;
      subscription.dispose();
      const query = client.getQueryCache().find({ queryKey, exact: true });
      if (query?.getObserversCount() === 0) client.removeQueries({ queryKey, exact: true });
    };
  }, [activity, client, enabled, resourceClass, retryScope, runtime, semantics, session.signal]);

  const current = enabled && sample?.semantics === semantics ? sample : undefined;
  const active = current?.value;
  const observation = active?.kind === 'ready' ? active.result.value : undefined;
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
  const refreshing = active?.kind === 'ready' && active.refreshing;
  const state = current?.refusal ?? project(observation, retainStale, refreshing);
  const refresh = useCallback(
    (reason: RefreshReason) => {
      const current = manual.current;
      if (!current || (retryFloor(client, retryScope)?.retryAt ?? 0) > Date.now()) return;
      if (client.getQueryState(current.queryKey)?.error instanceof AuthorizationRefusal) {
        if (reason === 'user')
          void client.resetQueries({ queryKey: current.queryKey, exact: true });
      } else current.subscription.refresh(reason);
    },
    [client, retryScope],
  );
  const reload = useCallback(() => refresh('user'), [refresh]);
  return { state, reload, refresh, refreshing: state.status === 'ready' && refreshing };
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
