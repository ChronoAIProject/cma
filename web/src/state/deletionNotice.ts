import { tabStorage } from './persisted';

const fallback = new Map<string, readonly string[]>();
const storageKey = (viewerId: string) => `cma:deletion-notice:v1:${encodeURIComponent(viewerId)}`;

export function clearDeletionNoticeRecovery() {
  fallback.clear();
}

export function readDismissedDeletionNotices(viewerId: string): readonly string[] {
  const memory = fallback.get(viewerId);
  if (memory) return memory;
  try {
    const value: unknown = JSON.parse(tabStorage().getItem(storageKey(viewerId)) ?? '[]');
    return Array.isArray(value) && value.every((item) => typeof item === 'string') ? value : [];
  } catch {
    return [];
  }
}

export function retainDismissedDeletionNotices(viewerId: string, dismissed: readonly string[]) {
  try {
    tabStorage().setItem(storageKey(viewerId), JSON.stringify(dismissed));
    fallback.delete(viewerId);
  } catch {
    fallback.set(viewerId, dismissed);
  }
}
