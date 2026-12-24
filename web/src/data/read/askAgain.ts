import { focusManager } from '@tanstack/react-query';
import type { ReadAccount } from './account';

/** Ask now, or as soon as the server allows it. Resolves to whether a value came back. */
export async function askAgain({ authority, cache }: ReadAccount, queryHash: string) {
  const query = cache.getQueryCache().get(queryHash);
  if (!query || !authority.canRead() || !focusManager.isFocused()) return false;
  const before = query.state.dataUpdateCount;
  // Whoever asks has a reason to doubt the value, so it is not fresh until the answer comes.
  query.invalidate();
  // Without a connection this ends at once. The request is sent when the connection returns.
  await cache.refetchQueries({ queryKey: query.queryKey, exact: true }, { cancelRefetch: false });
  const { status, isInvalidated, dataUpdateCount } = query.state;
  return authority.canRead() && status === 'success' && !isInvalidated && dataUpdateCount > before;
}
