import { useEffect, useRef, type RefObject } from 'react';
import type { FileChange } from '../fileChanges';

export function useChangedDirectory(
  directory: string,
  changes: ReadonlyMap<string, FileChange> | undefined,
  active: boolean,
  listed: boolean,
  lifetime: RefObject<AbortController | undefined>,
  load: (path: string, signal: AbortSignal) => Promise<boolean>,
) {
  const parent = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf('/')));
  const changed = JSON.stringify(
    [...(changes?.values() ?? [])]
      .filter(({ path }) => parent(path) === directory)
      .map(({ path, added, removed }) => [path, added, removed])
      .sort(),
  );
  const previous = useRef({ directory, changed });
  useEffect(() => {
    if (!active || !listed) return;
    const prior = previous.current;
    previous.current = { directory, changed };
    if (prior.directory !== directory || prior.changed === changed || changed === '[]') return;
    const signal = lifetime.current?.signal;
    if (signal && !signal.aborted) void load(directory, signal);
  }, [active, changed, directory, lifetime, listed, load]);
}
