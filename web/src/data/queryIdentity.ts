import { createContext, useCallback, useContext, useSyncExternalStore } from 'react';
import {
  useAuthenticatedSubject,
  useIdentityUncertain,
  useSessionReadSignal,
} from '../auth/context';

export const QueryAuthorityEpoch = createContext(0);
export const QueryIdentityReady = createContext(true);

export function useQuerySession() {
  const subject = useAuthenticatedSubject();
  const signal = useSessionReadSignal();
  const uncertain = useIdentityUncertain();
  const ready = useContext(QueryIdentityReady);
  const epoch = useContext(QueryAuthorityEpoch);
  const subscribe = useCallback(
    (notify: () => void) => {
      signal?.addEventListener('abort', notify);
      return () => signal?.removeEventListener('abort', notify);
    },
    [signal],
  );
  const paused = useSyncExternalStore(
    subscribe,
    () => signal?.aborted === true,
    () => true,
  );
  return { subject, signal, epoch, ready: ready && !uncertain && !paused };
}
