import { useSuspenseQuery } from '@tanstack/react-query';

export function useRouteQueryFixture<T>(read: () => Promise<T>) {
  return useSuspenseQuery({ queryKey: ['route-fixture'], queryFn: read, retry: false }).data;
}
