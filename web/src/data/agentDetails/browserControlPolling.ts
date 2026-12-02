import { focusManager, useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { useReadVisible } from '../readScope';
import { resourceScopeId, useResourceQueryClient } from '../resourceQuery';

export function browserControlConnected() {
  return focusManager.isFocused() && navigator.onLine;
}

export function subscribeToBrowserControlConnection(notify: () => void) {
  const unsubscribe = focusManager.subscribe(notify);
  window.addEventListener('online', notify);
  window.addEventListener('offline', notify);
  return () => {
    unsubscribe();
    window.removeEventListener('online', notify);
    window.removeEventListener('offline', notify);
  };
}

export function useBrowserControlPolling(
  binding: object,
  active: boolean,
  reconcile: (signal: AbortSignal) => Promise<unknown>,
) {
  const enabled = useReadVisible(active);
  const observer = useId();
  const client = useResourceQueryClient();
  useQuery(
    // The scope identifies the lease. Reconciliation uses the current view of it.
    {
      queryKey: ['browser-control-poll', resourceScopeId(binding), observer],
      queryFn: async ({ signal }) => {
        await reconcile(signal);
        return true;
      },
      enabled,
      initialData: true,
      refetchOnMount: false,
      refetchOnReconnect: false,
      refetchOnWindowFocus: false,
      refetchInterval: 1000,
      retry: false,
      gcTime: 0,
      notifyOnChangeProps: [],
    },
    client,
  );
}
