import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';

const AgentInventoryRefreshContext = createContext<EventTarget | null>(null);

export function AgentInventoryRefreshProvider({ children }: { readonly children: ReactNode }) {
  const [events] = useState(() => new EventTarget());
  return <AgentInventoryRefreshContext value={events}>{children}</AgentInventoryRefreshContext>;
}

/** Each view retries its own authorized query, including its current filters and page. */
export function useAgentInventoryRefresh(scope: string, reload: () => void): () => void {
  const events = useContext(AgentInventoryRefreshContext);
  const type = `refresh:${scope}`;
  useEffect(() => {
    if (events === null) return;
    events.addEventListener(type, reload);
    return () => events.removeEventListener(type, reload);
  }, [events, type, reload]);
  return useCallback(() => {
    if (events === null) reload();
    else events.dispatchEvent(new Event(type));
  }, [events, type, reload]);
}
