import { ApiError } from '@cma/client';
import type { QueryClient } from '@tanstack/react-query';
import { classifyReadFailure } from './readFailure';

export type ResourceKind = 'sandbox' | 'workspace' | 'agent';
export type ResourcePoint = readonly [ResourceKind, string];

interface Evidence {
  readonly generation: number;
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
  private readonly evidence = new Map<string, Evidence>();
  private readonly listeners = new Set<() => void>();
  private readonly refreshed = new Map<string, number>();
  private retired = false;

  snapshot = () => this.generation;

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

  refuse(point: ResourcePoint, ticket: number, status: number) {
    const previous = this.current(point);
    if (this.retired || previous?.withdrawn || (previous && previous.generation > ticket)) return;
    this.set(point, status, true);
  }

  restore(point: ResourcePoint, refused: Evidence, revalidateAt?: string | null) {
    if (this.retired || !refused.withdrawn || this.current(point) !== refused) return;
    if (revalidateAt != null && !(Date.parse(revalidateAt) > Date.now())) return;
    this.set(point, refused.status, false);
    return this.generation;
  }

  refreshOnce(projection: string, generation: number) {
    if (this.retired || generation <= (this.refreshed.get(projection) ?? 0)) return false;
    this.refreshed.set(projection, generation);
    return true;
  }

  retire() {
    this.retired = true;
    this.generation++;
    this.evidence.clear();
    this.refreshed.clear();
    this.notify();
  }

  private set(point: ResourcePoint, status: number, withdrawn: boolean) {
    this.evidence.set(JSON.stringify(point), {
      generation: ++this.generation,
      status,
      withdrawn,
    });
    this.notify();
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
