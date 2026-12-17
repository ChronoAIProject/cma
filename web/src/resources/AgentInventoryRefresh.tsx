import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';

const AgentInventoryRefreshContext = createContext<EventTarget | null>(null);

export function AgentInventoryRefreshProvider({ children }: { readonly children: ReactNode }) {
  const [events] = useState(() => new EventTarget());
  return <AgentInventoryRefreshContext value={events}>{children}</AgentInventoryRefreshContext>;
}

/** Each view retries its own authorized query, including its current filters and page. */
export function useAgentInventoryRefresh(
  scope: string,
  reload: () => void,
  initiate?: () => boolean,
): () => void {
  const events = useContext(AgentInventoryRefreshContext);
  const [view] = useState(() => ({}));
  const type = `refresh:${scope}`;
  useEffect(() => {
    if (events === null) return;
    const refresh = (event: Event) => {
      if ((event as CustomEvent<unknown>).detail !== view) reload();
    };
    events.addEventListener(type, refresh);
    return () => events.removeEventListener(type, refresh);
  }, [events, type, reload, view]);
  return useCallback(() => {
    if (initiate && !initiate()) return;
    if (events === null) {
      if (!initiate) reload();
    } else {
      events.dispatchEvent(new CustomEvent(type, { detail: initiate ? view : undefined }));
    }
  }, [events, type, reload, initiate, view]);
}
