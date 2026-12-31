import { useCallback, useRef, useState } from 'react';

const paused = AbortSignal.abort();

export function useReadAuthorityLifetime(createCancellation: () => AbortController) {
  const controller = useRef<AbortController | undefined>(undefined);
  const minimum = useRef<number | undefined>(undefined);
  const [signal, setSignal] = useState(paused);
  const allow = useCallback(
    (allowed: boolean) => {
      if (!allowed) {
        controller.current?.abort();
        controller.current = undefined;
        setSignal(paused);
      } else if (controller.current === undefined) {
        controller.current = createCancellation();
        setSignal(controller.current.signal);
      }
      return controller.current?.signal;
    },
    [createCancellation],
  );
  const suspend = useCallback(
    (nextAttempt: number, supersede: boolean) => {
      if (!supersede && minimum.current !== undefined) return false;
      minimum.current = nextAttempt;
      allow(false);
      return true;
    },
    [allow],
  );
  const confirm = useCallback((attempt?: number) => {
    if (minimum.current !== undefined && (attempt === undefined || attempt < minimum.current))
      return false;
    minimum.current = undefined;
    return true;
  }, []);
  const retire = useCallback(() => {
    minimum.current = undefined;
    controller.current?.abort();
    controller.current = undefined;
  }, []);
  return { signal, allow, suspend, confirm, retire };
}
