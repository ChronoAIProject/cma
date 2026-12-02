import { notifyManager, useSuspenseQuery, type QueryKey } from '@tanstack/react-query';

export function flushQueryNotificationsInAct() {
  notifyManager.setScheduler(queueMicrotask);
}

export function useTestSuspenseQuery<Value>(queryKey: QueryKey, queryFn: () => Promise<Value>) {
  return useSuspenseQuery({ queryKey, queryFn });
}
