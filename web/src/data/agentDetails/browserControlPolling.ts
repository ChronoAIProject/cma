import { focusManager, useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { authorityQueryKey } from '../authorityQueryKey';
import { useQuerySession } from '../queryIdentity';
import { useReadVisible } from '../readScope';
import { useResourceQueryClient } from '../resourceQuery';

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
  viewer: string | undefined,
  binding: object,
  active: boolean,
  reconcile: (signal: AbortSignal) => Promise<unknown>,
) {
  const enabled = useReadVisible(active);
  const observer = useId();
  const client = useResourceQueryClient();
  const { subject, epoch, signal } = useQuerySession();
  useQuery(
    // The scope identifies the lease. Reconciliation uses the current view of it.
    {
      queryKey: authorityQueryKey(
        viewer ?? subject,
        epoch,
        signal,
        binding,
        'browser-control-poll',
        observer,
      ),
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
