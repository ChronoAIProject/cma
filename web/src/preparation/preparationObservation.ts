import type { AgentLifecycleOperationView } from '../api/client';

// The Task Home handoff carries the same observation to the Agent route.
// Keep its local timestamp with the snapshot for as long as either view owns it.
const receivedAt = new WeakMap<AgentLifecycleOperationView, number>();

export function recordPreparationObservation(
  operation: AgentLifecycleOperationView,
  previous?: AgentLifecycleOperationView,
) {
  if (receivedAt.has(operation)) return;
  const unchanged =
    previous?.id === operation.id &&
    previous.accepted_at === operation.accepted_at &&
    previous.events.length === operation.events.length &&
    previous.events.every((event, index) => {
      const next = operation.events[index];
      return event.sequence === next?.sequence && event.occurred_at === next.occurred_at;
    });
  receivedAt.set(
    operation,
    (unchanged ? receivedAt.get(previous) : undefined) ?? performance.now(),
  );
}

export function preparationObservedAt(operation?: AgentLifecycleOperationView) {
  return operation && receivedAt.get(operation);
}
