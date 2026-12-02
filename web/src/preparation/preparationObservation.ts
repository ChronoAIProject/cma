import type { AgentLifecycleOperationView, CmaWebClient } from '../api/client';
import { orderedProvisioningEvents } from '../create/agentProvisioning';

export function preparationServerTiming(operation?: AgentLifecycleOperationView) {
  const value = operation?.accepted_at;
  const start = Date.parse(value ?? '');
  const acceptedAt = Number.isFinite(start) ? value : undefined;
  const timed = orderedProvisioningEvents(operation)
    .map((event) => ({ event, time: Date.parse(event.occurred_at) }))
    .filter(({ time }) => Number.isFinite(time) && (acceptedAt === undefined || time >= start));
  // Event sequence orders the history. Timestamps can arrive out of order.
  const observed =
    acceptedAt === undefined
      ? undefined
      : timed.reduce((latest, item) => Math.max(latest, item.time), start);
  return { acceptedAt, timed, observed };
}

export interface PreparationAnchor {
  readonly time: number;
  readonly sample: number;
}

export function advancePreparationAnchor(
  previous: PreparationAnchor | undefined,
  next: PreparationAnchor,
) {
  // Compare both clocks at the same monotonic instant. Delayed evidence can
  // be newer than the last event and still trail the live projection.
  return previous && previous.time + (next.sample - previous.sample) >= next.time ? previous : next;
}

const anchors = new WeakMap<AgentLifecycleOperationView, PreparationAnchor>();
// Recover the same projection after a view remounts or drops its unreadable snapshot.
// The cache is tab-local and contains only timing evidence from authorized reads.
const recentAnchors = new WeakMap<CmaWebClient, Map<string, PreparationAnchor>>();
const recentLimit = 32;

export function recordPreparationObservation(
  operation: AgentLifecycleOperationView,
  client: CmaWebClient,
  owner?: string,
) {
  const { acceptedAt, observed } = preparationServerTiming(operation);
  if (acceptedAt === undefined || observed === undefined) return;
  const next = {
    time: Math.max(observed, operation.responseTime ?? observed),
    sample: performance.now(),
  };
  if (owner === undefined) {
    anchors.set(operation, advancePreparationAnchor(anchors.get(operation), next));
    return;
  }
  let recent = recentAnchors.get(client);
  if (!recent) {
    recent = new Map();
    recentAnchors.set(client, recent);
  }
  const key = JSON.stringify([owner, operation.id, Date.parse(acceptedAt)]);
  const anchor = advancePreparationAnchor(recent.get(key), next);
  recent.delete(key);
  recent.set(key, anchor);
  if (recent.size > recentLimit) recent.delete(recent.keys().next().value!);
  anchors.set(operation, anchor);
}

export function preparationObservationAnchor(operation?: AgentLifecycleOperationView) {
  return operation && anchors.get(operation);
}
