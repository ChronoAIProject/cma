import { useEffect, useRef } from 'react';
import type { FileNavigationMemory } from './useFileNavigation';

export function useInitialFileListing(
  active: boolean,
  preserveListing: boolean,
  initialRoot: string,
  navigationMemory: FileNavigationMemory | undefined,
  load: (path: string) => Promise<boolean>,
  cancel: () => void,
) {
  const started = useRef(false);
  const retained = active || preserveListing;
  useEffect(() => {
    if (!retained) return;
    started.current = false;
    return cancel;
  }, [retained, initialRoot, load, navigationMemory, cancel]);
  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    queueMicrotask(() => {
      if (cancelled || started.current) return;
      started.current = true;
      void load(initialRoot);
      const remembered = navigationMemory?.read();
      if (remembered !== undefined && remembered !== initialRoot) void load(remembered);
    });
    return () => {
      cancelled = true;
    };
  }, [active, retained, initialRoot, load, navigationMemory]);
}
