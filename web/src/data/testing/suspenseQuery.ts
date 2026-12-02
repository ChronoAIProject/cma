import { useSuspenseQuery, type QueryKey } from '@tanstack/react-query';

export function useTestSuspenseQuery<Value>(queryKey: QueryKey, queryFn: () => Promise<Value>) {
  return useSuspenseQuery({ queryKey, queryFn });
}
