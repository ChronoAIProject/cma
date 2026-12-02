import type { AgentLifecycleOperationView } from '../api/client';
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

// The Task Home handoff carries the same observation to the Agent route.
// Retain its projection for as long as either view owns the snapshot.
const anchors = new WeakMap<AgentLifecycleOperationView, PreparationAnchor>();

export function recordPreparationObservation(
  operation: AgentLifecycleOperationView,
  previous?: AgentLifecycleOperationView,
) {
  if (anchors.has(operation)) return;
  const { observed } = preparationServerTiming(operation);
  if (observed === undefined) return;
  const related = previous?.id === operation.id && previous.accepted_at === operation.accepted_at;
  anchors.set(
    operation,
    advancePreparationAnchor(related ? anchors.get(previous) : undefined, {
      time: observed,
      sample: performance.now(),
    }),
  );
}

export function preparationObservationAnchor(operation?: AgentLifecycleOperationView) {
  return operation && anchors.get(operation);
}
