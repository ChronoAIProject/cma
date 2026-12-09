import { notifyManager } from '@tanstack/react-query';

export function flushQueryNotificationsInAct() {
  notifyManager.setScheduler(queueMicrotask);
}
