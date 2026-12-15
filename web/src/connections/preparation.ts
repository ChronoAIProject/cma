import type { ConnectionReport } from './client';
import { readConnectionReadiness } from '../data/connections/readiness';
import { readWithConnectionCooldown } from '../data/connections/readCooldown';
import { startConnectionRead } from '../data/connections/transientRead';
import { subscribeToPageFocus } from '../data/pageFocus';
import { createQueryClient } from '../data/queryClient';

export const PREPARED_SEND_WINDOW_MS = 1000;

export interface AgentConnectionObservation {
  readonly report: ConnectionReport;
  readonly observedAt: number;
  readonly prepared: boolean;
}

/** A caller must still guard its exact authorized view before consuming this once. */
export function createPreparedConnectionHandoff(observation: AgentConnectionObservation) {
  let consumed = false;
  const generation = preparationGeneration;
  return () => {
    if (consumed || generation !== preparationGeneration) return undefined;
    consumed = true;
    if (!observation.prepared || !observation.report.ready || document.hidden) return undefined;
    const age = performance.now() - observation.observedAt;
    return age >= 0 && age <= PREPARED_SEND_WINDOW_MS ? observation.report : undefined;
  };
}

interface Preparation {
  readonly agentId: string;
  readonly owner: string;
  readonly request: ReturnType<typeof startConnectionRead<AgentConnectionObservation>>;
  readonly result: Promise<AgentConnectionObservation>;
  readonly reusable: () => boolean;
  readonly stopWatching: () => void;
  transferred: boolean;
}

let preparations = new WeakMap<object, Preparation>();
let preparationGeneration = 0;
const pendingPreparations = new Set<Preparation>();
// A prepared read outlives the creation view until the matching Agent consumes it.
const preparationClient = createQueryClient();

export function clearConnectionPreparations() {
  preparationGeneration++;
  for (const value of pendingPreparations) {
    value.request.cancel();
    value.stopWatching();
  }
  pendingPreparations.clear();
  preparations = new WeakMap();
  void preparationClient.cancelQueries();
  preparationClient.clear();
}

async function check(
  context: object | undefined,
  agentId: string,
  owner: string | undefined,
  signal: AbortSignal,
  prepared: boolean,
) {
  const report = await readWithConnectionCooldown(context, owner, signal, () =>
    readConnectionReadiness({ type: 'agent', id: agentId }, signal),
  );
  signal.throwIfAborted();
  return { report, observedAt: performance.now(), prepared };
}

/** The server authorizes this exact owner target before reading its required services. */
export function prepareAgentConnections(context: object, agentId: string, owner: string) {
  const previous = preparations.get(context);
  previous?.request.cancel();
  previous?.stopWatching();
  if (previous) pendingPreparations.delete(previous);
  const request = startConnectionRead(
    preparationClient,
    (signal) => check(context, agentId, owner, signal, true),
    { owner, epoch: preparationGeneration },
  );
  let reusable = !document.hidden;
  let expiry: ReturnType<typeof setTimeout> | undefined;
  const stopWatching = () => {
    stopWatchingFocus();
    window.removeEventListener('blur', discard);
    clearTimeout(expiry);
  };
  const discard = () => {
    reusable = false;
    stopWatching();
    pendingPreparations.delete(value);
  };
  const stopWatchingFocus = subscribeToPageFocus(discard);
  window.addEventListener('blur', discard);
  const value: Preparation = {
    agentId,
    owner,
    request,
    result: request.result.then(
      (observation) => {
        if (reusable && !request.cancelled) expiry = setTimeout(discard, PREPARED_SEND_WINDOW_MS);
        else stopWatching();
        return observation;
      },
      (error: unknown) => {
        discard();
        throw error;
      },
    ),
    reusable: () => reusable,
    stopWatching,
    transferred: false,
  };
  preparations.set(context, value);
  pendingPreparations.add(value);
  void value.result.catch(() => undefined);
  return {
    handoff() {
      if (preparations.get(context) === value && !request.cancelled) value.transferred = true;
    },
    release() {
      if (value.transferred) return;
      request.cancel();
      discard();
      if (preparations.get(context) === value) preparations.delete(context);
    },
  };
}

/** Consume only the matching creation handoff after the personal view is authorized. */
export async function readAgentConnections(
  context: object | undefined,
  agentId: string,
  owner: string | undefined,
  signal: AbortSignal,
): Promise<AgentConnectionObservation> {
  signal.throwIfAborted();
  const value = context === undefined ? undefined : preparations.get(context);
  if (value === undefined || !value.transferred)
    return check(context, agentId, owner, signal, false);
  preparations.delete(context!);
  if (value.agentId !== agentId || value.owner !== owner) {
    value.request.cancel();
    value.stopWatching();
    pendingPreparations.delete(value);
    return check(context, agentId, owner, signal, false);
  }
  const abort = () => value.request.cancel();
  signal.addEventListener('abort', abort, { once: true });
  try {
    const observation = await value.result;
    signal.throwIfAborted();
    if (value.request.cancelled)
      throw new DOMException('Connection check cancelled.', 'AbortError');
    return { ...observation, prepared: value.reusable() && !document.hidden };
  } finally {
    value.stopWatching();
    pendingPreparations.delete(value);
    signal.removeEventListener('abort', abort);
  }
}
