import type { OperatorClient } from '../../api/operator';
import { useDomainQuery, useReadVisible } from '../readScope';

export function useSandboxOverview(client: OperatorClient) {
  const visible = useReadVisible();
  const query = useDomainQuery(
    'operator',
    client.admin,
    ['sandbox-overview'],
    (signal) => client.admin.sandboxOverview({ signal }),
    {
      enabled: visible,
      retry: false,
      staleTime: 30_000,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
  );
  return {
    data: query.error ? undefined : query.data,
    failed: query.isError,
    busy: query.isFetching,
    refresh: () => {
      if (visible && query.authority.canRead()) void query.refetch({ cancelRefetch: false });
    },
  };
}
