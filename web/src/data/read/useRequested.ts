import { useCallback, useState } from 'react';

/**
 * Whether something that the user asked for is still running. What the app reads by itself does
 * not count, so a button can say that it works only after somebody has pressed it.
 */
export function useRequested(queryHash: string) {
  // It can still run when the page already shows another read.
  const [latest, setLatest] = useState<{ readonly queryHash: string }>();
  const follow = useCallback(
    <T>(attempt: Promise<T>): Promise<T> => {
      const request = { queryHash };
      setLatest(request);
      return attempt.finally(() =>
        setLatest((current) => (current === request ? undefined : current)),
      );
    },
    [queryHash],
  );
  return { requested: latest?.queryHash === queryHash, follow };
}
