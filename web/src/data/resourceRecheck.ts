import { focusManager, hashKey, type QueryClient } from '@tanstack/react-query';
import { raceWithAbortSignal } from '@cma/client';
import type { ResourceViewsClient } from '../resources/client';
import { observeAuthority } from './authorizedObservation';
import { retryFloor } from './authorizedRetry';
import type { AuthorizedValue } from './authorizedTypes';
import { classifyReadFailure } from './readFailure';
import { queryReadRuntime, readAuthority } from './readRuntime';
import { readOnce, type ReadIdentity } from './readScheduler';
import {
  resourceRefusalError,
  resourceRefusalStatus,
  type resourceRefusals,
  type ResourcePoint,
} from './resourceRefusal';

type Refusals = ReturnType<typeof resourceRefusals>;
type Refusal = NonNullable<ReturnType<Refusals['current']>>;

export function restoreResourcePoint(
  scope: Refusals,
  point: ResourcePoint,
  evidence: Refusal,
  attempt: number,
  revalidateAt?: string | null,
) {
  if (scope.current(point) === evidence)
    return scope.restore(point, evidence, attempt, revalidateAt);
}

export function agentPointRetryKey(source: number | null, id: string, effective: boolean) {
  return ['resources', source, 'agent-point', id, effective ? 'access' : 'detail'] as const;
}

interface RecheckContext {
  readonly client: QueryClient;
  readonly viewer: string;
  readonly epoch: number;
  readonly sourceId: number | null;
  readonly scope: Refusals;
}

interface Gesture {
  readonly generation: number;
  readonly shared: boolean;
  readonly signal: AbortSignal;
  readonly visible: () => boolean;
}

type Outcome = 'settled' | 'retry';
interface Pending {
  readonly evidence: Refusal;
  readonly proof: Promise<Outcome>;
  shared: boolean;
}

const pendingByClient = new WeakMap<
  QueryClient,
  { readonly points: Map<string, Pending>; readonly running: Set<Promise<Outcome>> }
>();

export function recheckWithdrawnAgent(
  context: RecheckContext,
  source: ResourceViewsClient,
  id: string,
  gesture: Gesture,
): Promise<Outcome> {
  const { client, viewer, epoch, sourceId, scope } = context;
  const { signal, visible } = gesture;
  const point = ['agent', id] as const;
  const evidence = scope.current(point);
  if (!evidence?.withdrawn || evidence.generation > gesture.generation)
    return Promise.resolve('settled');
  const identity: ReadIdentity = [
    viewer,
    epoch,
    'manager',
    'resource',
    'resources',
    'inventory-recheck',
    sourceId,
    id,
  ];
  const runtime = queryReadRuntime(client);
  const authority = readAuthority(runtime, identity);
  const eligible = () =>
    !signal.aborted &&
    visible() &&
    focusManager.isFocused() &&
    !document.hidden &&
    authority.canRead();
  const current = () => eligible() && scope.current(point) === evidence;
  if (!current()) return Promise.resolve('settled');

  let pending = pendingByClient.get(client);
  if (!pending) {
    pending = { points: new Map(), running: new Set() };
    pendingByClient.set(client, pending);
  }
  const { points, running } = pending;
  const key = hashKey(identity);
  const existing = points.get(key);
  if (existing) {
    if (existing.evidence !== evidence) return Promise.resolve('retry');
    existing.shared ||= gesture.shared;
    return existing.proof;
  }

  const detailRetry = hashKey([viewer, epoch, ...agentPointRetryKey(sourceId, id, false)]);
  const accessRetry = hashKey([viewer, epoch, ...agentPointRetryKey(sourceId, id, true)]);
  const check = async (): Promise<Outcome> => {
    if (
      [detailRetry, accessRetry].some((key) => (retryFloor(client, key)?.retryAt ?? 0) > Date.now())
    )
      return 'retry';
    const attempt = scope.beginRead();
    let dispatched = false;
    const read = async (scheduledSignal: AbortSignal) => {
      const lifetime = AbortSignal.any([signal, scheduledSignal]);
      const observe = <Value>(
        retryScope: string,
        load: (request: AbortSignal) => Promise<AuthorizedValue<Value>>,
      ) =>
        observeAuthority({
          signal: lifetime,
          previous: undefined,
          retry: { client, scope: retryScope },
          retryWhen: (error) => error.retryAfterMs !== undefined,
          read: async (request) => {
            try {
              return await load(request);
            } catch (error) {
              const status = resourceRefusalStatus(error);
              if (status !== undefined && eligible() && !request.aborted)
                scope.refuse(point, attempt, status);
              throw error;
            }
          },
        });

      if (!current()) return { value: undefined };
      dispatched = true;
      const detail = await observe(detailRetry, async (signal) => {
        const value = await source.agents.readAccessible(id, { signal, timeoutMs: 3000 });
        if (value.id !== id) throw new Error('Agent access identity changed.');
        return { value };
      });
      if (detail.kind !== 'authorized' || !current()) return { value: undefined };
      if (!entry.shared && detail.value.access !== 'shared')
        return { value: { deadline: detail.deadline, checkedAccess: false } };

      const access = await observe(accessRetry, async (signal) => {
        const value = await source.resourceAccess.effective('agent', id, {
          signal,
          timeoutMs: 3000,
        });
        if (!value.capabilities.includes('view_details')) throw resourceRefusalError();
        if (
          detail.value.access !== 'shared' &&
          value.owner &&
          (value.owner.kind !== 'person' || !value.owner.is_current_person)
        )
          throw new Error('Agent access identity changed.');
        return { value, revalidateAt: value.revalidate_at };
      });
      return {
        value:
          access.kind === 'authorized'
            ? { deadline: Math.min(detail.deadline, access.deadline), checkedAccess: true }
            : undefined,
      };
    };

    const { value: proof } = await readOnce(
      runtime,
      { identity, enabled: true, activity: 'idle', resourceClass: 'detail', read },
      signal,
    );
    if (!current()) return 'settled';
    if (
      !dispatched ||
      !proof ||
      proof.deadline <= Date.now() ||
      (entry.shared && !proof.checkedAccess)
    )
      return 'retry';
    // Commit only after the scheduler has accepted the complete proof.
    restoreResourcePoint(scope, point, evidence, attempt, new Date(proof.deadline).toISOString());
    return 'settled';
  };

  const start = async (): Promise<Outcome> => {
    try {
      while (running.size >= 4)
        await raceWithAbortSignal(signal, () =>
          Promise.race([...running].map((active) => active.catch(() => undefined))),
        );
      if (!current()) return 'settled';
      const active = check();
      running.add(active);
      try {
        return await active;
      } finally {
        running.delete(active);
      }
    } catch (error) {
      return !eligible() || classifyReadFailure(error) === 'cancelled' ? 'settled' : 'retry';
    }
  };
  const proof = Promise.resolve()
    .then(start)
    .finally(() => points.delete(key));
  const entry = { evidence, proof, shared: gesture.shared };
  points.set(key, entry);
  return proof;
}
