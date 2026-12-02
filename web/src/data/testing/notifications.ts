import { notifyManager } from '@tanstack/react-query';

export function flushQueryNotificationsWithAct() {
  // Deliver query notifications with the promises already awaited by act().
  notifyManager.setScheduler(queueMicrotask);
}
