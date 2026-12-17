import { focusManager, hashKey, QueryClientContext } from '@tanstack/react-query';
import {
  useCallback,
  useContext,
  useLayoutEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from 'react';
import { raceWithAbortSignal, type EffectiveAccess } from '@cma/client';
import { useCmaClient } from '../api/context';
import { detailReadSource } from '../api/detailReads';
import { createQueryClient } from './queryClient';
import { useQuerySession } from './queryIdentity';
import { useAuthorizedQuery } from './useAuthorizedQuery';
import { resourceScopeId } from './sourceIdentity';
import { scheduledReadKey } from './readIdentity';
import { resourceProjection } from './resourceProjection';
import {
  resourceRefusalError,
  resourceRefusals,
  resourceRefusalStatus,
  type ResourcePoint,
} from './resourceRefusal';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import type { Observation } from './authorizedObservation';
import type { ReadResult } from './readScheduler';
import { agentPointRetryKey, restoreResourcePoint } from './resourceRecheck';
import { agentPointGrants, type AgentPointReader } from './agentPointRetry';
import { retryFloor } from './authorizedRetry';

export { resourceScopeId } from './sourceIdentity';

export function useResourceQueryClient() {
  const shared = useContext(QueryClientContext);
  // Standalone resource views already accept an explicit client.
  const [local] = useState(() => (shared ? undefined : createQueryClient()));
  return shared ?? local!;
}

export function useResourceAuthority() {
  const { subject, signal, epoch, ready } = useQuerySession();
  return { subject, session: signal, epoch, enabled: ready };
}

type QueryOptions<Value> = Parameters<typeof useAuthorizedQuery<Value>>[0];

interface ResourceEvidence {
  readonly withdrawn: (point: ResourcePoint) => boolean;
  readonly report: (point: ResourcePoint, error: unknown) => void;
}

interface Publication<Value> {
  readonly value: Value;
  readonly generation: number;
  readonly pointGeneration: number;
  readonly omitted: readonly ResourcePoint[];
}

function maskPublication<Value>(
  sample: Publication<Value> | undefined,
  filter: ReturnType<typeof resourceProjection>['filter'],
  scope: ReturnType<typeof resourceRefusals>,
  revision: number,
) {
  if (!sample || !filter) return sample;
  const omitted = [...sample.omitted];
  const value = filter(sample.value, (target) => {
    const blocked = scope.blocks(target, Math.min(sample.generation, revision));
    if (blocked) omitted.push(target);
    return blocked;
  }) as Value;
  return { ...sample, value, omitted };
}

const focused = () => focusManager.isFocused() && !document.hidden;
const rechecks = new WeakMap<Promise<unknown>, number>();
const freshPublications = new WeakMap<Promise<unknown>, { value?: unknown }>();

function useRefusalSource(source: object | undefined) {
  const client = useCmaClient();
  // The console's read wrapper and the application shell share view authority.
  return source && source === client.resourceViews
    ? (detailReadSource(client).resourceViews ?? source)
    : source;
}

export function useResourceRefusals(source: object | undefined) {
  const { subject, epoch } = useResourceAuthority();
  const client = useResourceQueryClient();
  const refusalSource = useRefusalSource(source);
  return resourceRefusals(client, subject ?? 'standalone', epoch, resourceScopeId(refusalSource));
}

export function useResourceQuery<Value>(
  source: object | undefined,
  options: Omit<QueryOptions<Value>, 'identity' | 'read'> & {
    readonly read:
      | ((signal: AbortSignal, evidence: ResourceEvidence) => Promise<AuthorizedValue<Value>>)
      | undefined;
    readonly observerOwned?: boolean;
    readonly standaloneViewer?: string;
  },
) {
  const { subject, epoch, enabled, session } = useResourceAuthority();
  const client = useResourceQueryClient();
  const { retryKey, key, read, standaloneViewer, ...query } = options;
  const viewer = subject ?? standaloneViewer ?? 'standalone';
  const sourceId = resourceScopeId(source);
  const refusalSource = useRefusalSource(source);
  const refusalSourceId = resourceScopeId(refusalSource);
  const scope = resourceRefusals(client, viewer, epoch, refusalSourceId);
  const recheckContext = useMemo(
    () => ({ client, viewer, epoch, sourceId: refusalSourceId, scope, session, enabled }),
    [client, viewer, epoch, refusalSourceId, scope, session, enabled],
  );
  const revision = useSyncExternalStore(scope.subscribe, scope.snapshot);
  const { point, parent, filter, checksCapabilities } = resourceProjection(key);
  const resourceKey = ['resources', sourceId] as const;
  const queryKey = scheduledReadKey([
    viewer,
    epoch,
    'manager',
    'resource',
    'resources',
    'read',
    sourceId,
    ...key,
  ]);
  const projectionKey = hashKey(queryKey);
  const projectionEnabled = enabled && read !== undefined;
  const pointRetryKey =
    point?.[0] === 'agent' && (key[0] === 'agent-detail' || checksCapabilities)
      ? agentPointRetryKey(refusalSourceId, point[1], checksCapabilities)
      : undefined;
  const authorized = useAuthorizedQuery<Publication<Value>>(
    {
      ...query,
      identity: { userId: viewer, authEpoch: epoch },
      key: [...resourceKey, ...key],
      retryKey: retryKey
        ? [...resourceKey, 'retry', ...retryKey]
        : (pointRetryKey ?? [...resourceKey, ...key]),
      retryWhen: pointRetryKey
        ? (error) => error.retryAfterMs !== undefined || query.retryWhen?.(error) === true
        : query.retryWhen,
      read:
        read &&
        (async (signal) => {
          const generation = scope.snapshot();
          const promise = client.getQueryCache().get(projectionKey)?.promise;
          const fresh = promise && freshPublications.get(promise);
          const refused = point && scope.current(point);
          const refusedParent = parent && scope.current(parent);
          const paired = promise && agentPointGrants.get(promise);
          if (paired) agentPointGrants.delete(promise);
          if (refusedParent?.withdrawn) throw resourceRefusalError(refusedParent.status);
          if (paired && paired.evidence !== refused)
            throw new DOMException('Agent access check ended.', 'AbortError');
          if (refused?.withdrawn) {
            if (!paired && (!promise || rechecks.get(promise) !== refused.generation))
              throw resourceRefusalError(refused.status);
            if (promise) rechecks.delete(promise);
          }
          const request = paired ? AbortSignal.any([signal, paired.signal]) : signal;
          request.throwIfAborted();
          const attempt = scope.beginRead();
          const omitted: ResourcePoint[] = [];
          const report = (target: ResourcePoint, error: unknown) => {
            request.throwIfAborted();
            const status = resourceRefusalStatus(error);
            if (status === undefined) return;
            scope.refuse(target, attempt, status);
            if (filter && scope.blocks(target, generation)) omitted.push(target);
          };
          let result: AuthorizedValue<Value>;
          try {
            result = await read(request, {
              withdrawn: (target) => scope.current(target)?.withdrawn === true,
              report,
            });
            request.throwIfAborted();
            if (
              checksCapabilities &&
              !(result.value as EffectiveAccess).capabilities.includes('view_details')
            )
              throw resourceRefusalError();
          } catch (error) {
            if (point) report(point, error);
            throw error;
          }
          let publishedAt = generation;
          if (parent && scope.blocks(parent, generation))
            throw resourceRefusalError(scope.current(parent)?.status);
          if (paired) {
            const publication = await paired.publish(result, request);
            publishedAt = publication.generation;
            result = { ...result, revalidateAt: publication.revalidateAt };
          } else if (point && refused?.withdrawn)
            publishedAt =
              restoreResourcePoint(scope, point, refused, attempt, result.revalidateAt) ??
              generation;
          if (point && scope.blocks(point, publishedAt))
            throw resourceRefusalError(scope.current(point)?.status);

          // Restoring a point only refreshes its own proof. Child rows keep their original read ticket.
          const publication = maskPublication(
            { value: result.value, generation, pointGeneration: publishedAt, omitted },
            filter,
            scope,
            generation,
          )!;
          if (fresh) fresh.value = result.value;
          return { ...result, value: publication };
        }),
    },
    client,
  );
  const sample = authorized.state.status === 'ready' ? authorized.state.value : undefined;
  const masked = useMemo(
    () => maskPublication(sample, filter, scope, revision),
    // The external store increments revision when masking can change for this sample.
    // eslint-disable-next-line react-hooks/preserve-manual-memoization
    [sample, filter, scope, revision],
  );
  const refused = point && scope.current(point);
  const parentRefused = parent && scope.current(parent);
  const blocked =
    projectionEnabled &&
    (
      [
        [refused, sample?.pointGeneration],
        [parentRefused, sample?.generation],
      ] as const
    ).find(
      ([evidence, generation]) =>
        evidence &&
        (evidence.withdrawn || (generation !== undefined && evidence.generation > generation)),
    )?.[0];
  const { refresh: refreshAuthorized, withdrawAndReload: withdrawAuthorized } = authorized;
  const pointReader = useMemo<AgentPointReader | undefined>(() => {
    if (!projectionEnabled || point?.[0] !== 'agent' || !pointRetryKey) return;
    const retryScope = hashKey([viewer, epoch, ...pointRetryKey]);
    return {
      scope,
      id: point[1],
      leg: checksCapabilities ? 'access' : 'detail',
      prepare: () => {
        const query = client.getQueryCache().get(projectionKey);
        if (
          !query ||
          query.state.fetchStatus !== 'idle' ||
          (retryFloor(client, retryScope)?.retryAt ?? 0) > Date.now()
        )
          return;
        return (grant) => {
          const previous = query.promise;
          refreshAuthorized('user');
          const active = query.promise;
          if (!active || active === previous) return;
          agentPointGrants.set(active, grant);
          return active;
        };
      },
    };
  }, [
    projectionEnabled,
    point,
    pointRetryKey,
    viewer,
    epoch,
    scope,
    checksCapabilities,
    client,
    projectionKey,
    refreshAuthorized,
  ]);
  useLayoutEffect(() => {
    if (
      !blocked &&
      projectionEnabled &&
      filter &&
      masked &&
      scope.refreshProjection(projectionKey, masked.omitted, masked.generation)
    )
      refreshAuthorized('event');
  }, [blocked, filter, masked, projectionEnabled, projectionKey, refreshAuthorized, scope]);

  const withdrawalGeneration = refused?.withdrawn ? refused.generation : undefined;
  const refreshFresh = async (signal: AbortSignal) => {
    const query = client.getQueryCache().get(projectionKey);
    if (!query || !focused() || query.state.fetchStatus === 'paused') return;
    const previous = query.promise;
    if (query.state.fetchStatus !== 'idle' && previous)
      await raceWithAbortSignal(signal, () =>
        previous.then(
          () => undefined,
          () => undefined,
        ),
      );
    signal.throwIfAborted();
    if (!focused() || query.state.fetchStatus !== 'idle') return;
    const before = query.promise;
    refreshAuthorized('user');
    const active = query.promise;
    if (!active || active === before) return;
    // Only the scheduler fetch started by this dispatch can supply discovery.
    const fresh: { value?: unknown } = {};
    freshPublications.set(active, fresh);
    try {
      const sample = (await raceWithAbortSignal(signal, () => active)) as
        { result: ReadResult<Observation<Publication<Value>>> } | undefined;
      if (sample?.result.value.kind === 'authorized') return fresh.value as Value | undefined;
    } finally {
      freshPublications.delete(active);
    }
  };
  const refresh = useCallback(
    (reason: Parameters<typeof refreshAuthorized>[0]) => {
      if (withdrawalGeneration === undefined) {
        refreshAuthorized(reason);
        return;
      }
      if (reason !== 'user' || !focused()) return;
      const query = client.getQueryCache().get(projectionKey);
      const previous = query?.promise;
      refreshAuthorized('user');
      const active = query?.promise;
      // The scheduler starts an eligible Retry synchronously. Bind the grant to
      // that fetch, so queued or automatic reads cannot consume it later.
      if (active && active !== previous) rechecks.set(active, withdrawalGeneration);
    },
    [client, projectionKey, refreshAuthorized, withdrawalGeneration],
  );
  const reload = useCallback(() => refresh('user'), [refresh]);
  const withdrawAndReload = useCallback(() => {
    if (withdrawalGeneration === undefined) withdrawAuthorized();
    else reload();
  }, [reload, withdrawAuthorized, withdrawalGeneration]);
  const state: AuthorizedRead<Value> = blocked
    ? {
        status: 'error',
        httpStatus: blocked.status,
        message: resourceRefusalError(blocked.status).message,
        retryAt: authorized.state.status === 'error' ? authorized.state.retryAt : undefined,
      }
    : authorized.state.status === 'ready'
      ? { ...authorized.state, value: masked!.value }
      : authorized.state;
  return {
    ...authorized,
    state,
    refresh,
    reload,
    withdrawAndReload,
    refreshFresh,
    recheckContext,
    pointReader,
  };
}
