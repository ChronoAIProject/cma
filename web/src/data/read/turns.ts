import { raceWithAbortSignal } from '@cma/client';
import type { QueryClient } from '@tanstack/react-query';

/** Many rows can ask for their own details at once. The server gets them a few at a time. */
const atOnce = 4;

interface Endpoint {
  running: number;
  readonly waiting: Set<() => void>;
}
const endpoints = new WeakMap<QueryClient, Map<string, Endpoint>>();

/** Wait until fewer requests of the endpoint are running. Returns how to end the turn. */
export async function takeTurn(cache: QueryClient, name: string, signal: AbortSignal) {
  let all = endpoints.get(cache);
  if (!all) endpoints.set(cache, (all = new Map()));
  const endpoint = all.get(name) ?? { running: 0, waiting: new Set() };
  all.set(name, endpoint);
  const { waiting } = endpoint;

  while (endpoint.running >= atOnce)
    await raceWithAbortSignal(signal, () => new Promise<void>((wake) => waiting.add(wake)));
  endpoint.running += 1;
  return () => {
    endpoint.running -= 1;
    // Some of them may have given up, so all of them look again, in the same order.
    const woken = [...waiting];
    waiting.clear();
    for (const wake of woken) wake();
  };
}
