import { ApiError } from '@cma/client';
import type { QueryClient } from '@tanstack/react-query';
import { classifyReadFailure } from './readFailure';

export type ResourceKind = 'sandbox' | 'workspace' | 'agent';
export type ResourcePoint = readonly [ResourceKind, string];

interface Evidence {
  readonly attempt: number;
  readonly generation: number;
  readonly projectionGeneration: number;
  readonly status: number;
  readonly withdrawn: boolean;
}

const isRefusalStatus = (status: number) => [401, 403, 404, 410].includes(status);

export function resourceRefusalStatus(error: unknown) {
  if (
    error instanceof ApiError &&
    classifyReadFailure(error) === 'definitive' &&
    isRefusalStatus(error.status)
  )
    return error.status;
}

export function resourceRefusalError(status = 403) {
  return new ApiError(status, 'Current resource access is unavailable.');
}

class ResourceRefusals {
  private generation = 0;
  private attempt = 0;
  private readonly evidence = new Map<string, Evidence>();
  private readonly listeners = new Set<() => void>();
  private readonly refreshed = new Map<string, number>();
  private readonly omitted = new Map<string, Map<string, ResourcePoint>>();
  private retired = false;

  snapshot = () => this.generation;

  beginRead() {
    return ++this.attempt;
  }

  subscribe = (notify: () => void) => {
    this.listeners.add(notify);
    return () => {
      this.listeners.delete(notify);
    };
  };

  current(point: ResourcePoint) {
    return this.evidence.get(JSON.stringify(point));
  }

  blocks(point: ResourcePoint, ticket: number) {
    const evidence = this.current(point);
    return this.retired || (!!evidence && (evidence.withdrawn || evidence.generation > ticket));
  }

  refuse(point: ResourcePoint, attempt: number, status: number) {
    const previous = this.current(point);
    if (this.retired || (previous && previous.attempt >= attempt)) return;
    // A new denial fences older retries without scheduling another refresh for the same withdrawal.
    this.set(
      point,
      attempt,
      status,
      true,
      previous?.withdrawn ? previous.projectionGeneration : undefined,
    );
  }

  restore(point: ResourcePoint, refused: Evidence, attempt: number, revalidateAt?: string | null) {
    if (this.retired || !refused.withdrawn || this.current(point) !== refused) return;
    if (revalidateAt != null && !(Date.parse(revalidateAt) > Date.now())) return;
    return this.set(point, attempt, refused.status, false);
  }

  refreshProjection(projection: string, omitted: readonly ResourcePoint[], publication: number) {
    if (this.retired) return false;
    // Keep the association when the server also omits a withdrawn row, until a fresh read follows recovery.
    const pending = this.omitted.get(projection) ?? new Map<string, ResourcePoint>();
    for (const point of omitted) pending.set(JSON.stringify(point), point);
    let refresh = 0;
    for (const [key, point] of pending) {
      const evidence = this.current(point);
      if (!evidence || (!evidence.withdrawn && evidence.projectionGeneration <= publication)) {
        pending.delete(key);
        continue;
      }
      refresh = Math.max(refresh, evidence.projectionGeneration);
    }
    if (pending.size) this.omitted.set(projection, pending);
    else this.omitted.delete(projection);
    if (refresh <= (this.refreshed.get(projection) ?? 0)) return false;
    this.refreshed.set(projection, refresh);
    return true;
  }

  retire() {
    this.retired = true;
    this.generation++;
    this.evidence.clear();
    this.refreshed.clear();
    this.omitted.clear();
    this.notify();
  }

  private set(
    point: ResourcePoint,
    attempt: number,
    status: number,
    withdrawn: boolean,
    projectionGeneration?: number,
  ) {
    const generation = ++this.generation;
    this.evidence.set(JSON.stringify(point), {
      attempt,
      generation,
      projectionGeneration: projectionGeneration ?? generation,
      status,
      withdrawn,
    });
    this.notify();
    return generation;
  }

  private notify() {
    for (const notify of this.listeners) notify();
  }
}

const scopes = new WeakMap<QueryClient, Map<string, ResourceRefusals>>();

export function resourceRefusals(
  client: QueryClient,
  viewer: string,
  epoch: number,
  source: number | null,
) {
  let entries = scopes.get(client);
  if (!entries) {
    entries = new Map();
    scopes.set(client, entries);
  }
  const identity = JSON.stringify([viewer, epoch, source]);
  let scope = entries.get(identity);
  if (!scope) {
    scope = new ResourceRefusals();
    entries.set(identity, scope);
  }
  return scope;
}

export function clearResourceRefusals(client: QueryClient) {
  const entries = scopes.get(client);
  scopes.delete(client);
  for (const scope of entries?.values() ?? []) scope.retire();
}
