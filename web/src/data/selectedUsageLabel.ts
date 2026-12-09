import { createContext, useContext } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { metricsFailure, type MetricsFailure } from '../usage/metrics/failure';
import { retryUsageRead } from './retry';
import { useDomainQuery, useReadScope, useReadVisible } from './readScope';
import { QueryIdentity } from './queryIdentity';

export const SelectedResourceScope = createContext<object | undefined>(undefined);
type LabelResult = { name: string; error?: never } | { name?: never; error: MetricsFailure };

/** A remembered label belongs to the dashboard identity, even across picker remounts. */
export function useSelectedResourceLabel({
  key,
  load,
  active,
  scope,
}: {
  readonly key: string;
  readonly load: (signal: AbortSignal) => Promise<string>;
  readonly active: boolean;
  readonly scope: object;
}) {
  const source = useContext(SelectedResourceScope) ?? scope;
  const authority = useContext(QueryIdentity);
  const queryClient = useQueryClient();
  const visible = useReadVisible(active);
  const prefix = [...useReadScope('usage', source), 'selected-label'];
  const result = useDomainQuery(
    'usage',
    source,
    ['selected-label', key],
    async (signal): Promise<LabelResult> => {
      try {
        return { name: await retryUsageRead(scope, signal, load) };
      } catch (error) {
        signal.throwIfAborted();
        return { error: metricsFailure(error) };
      }
    },
    {
      enabled: visible,
      staleTime: Infinity,
      retry: false,
      retryOnMount: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
  );
  const error = result.data?.error;
  return {
    name: result.data?.name,
    error,
    remember: (selectedKey: string, name: string) => {
      if (!authority.canRead()) return;
      const queryKey = [...prefix, selectedKey];
      void queryClient.cancelQueries({ queryKey, exact: true });
      queryClient.setQueryData<LabelResult>(queryKey, { name });
    },
    retry: () => {
      if (visible && authority.canRead() && (!error?.retryAt || Date.now() >= error.retryAt))
        void result.refetch();
    },
  };
}
