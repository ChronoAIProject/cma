import { useCallback, useRef, type Dispatch, type SetStateAction } from 'react';
import type { AgentFileEntry } from '../../api/agentFiles';
import type { useAgentFileReads } from '../../data/agentFiles/reads';

type Listings = ReadonlyMap<string, readonly AgentFileEntry[]>;

export function useFileDirectoryListings({
  reads,
  setDirectories,
  markListingSuccess,
  markListingFailure,
}: {
  readonly reads: ReturnType<typeof useAgentFileReads>;
  readonly setDirectories: Dispatch<SetStateAction<Listings>>;
  readonly markListingSuccess: (path: string) => void;
  readonly markListingFailure: (path: string, cause: unknown, rename: boolean) => void;
}) {
  const pending = useRef(new Map<string, symbol>());
  const load = useCallback(
    async (path: string, signal?: AbortSignal, reason?: 'rename') => {
      if (signal?.aborted) return false;
      const request = Symbol();
      pending.current.set(path, request);
      const current = () => !signal?.aborted && pending.current.get(path) === request;
      try {
        const entries = await reads.list(path, signal);
        if (!current()) return false;
        setDirectories((value) => new Map(value).set(path, entries));
        markListingSuccess(path);
        return true;
      } catch (cause) {
        if (current() && !(cause instanceof DOMException && cause.name === 'AbortError'))
          markListingFailure(path, cause, reason === 'rename');
        return false;
      } finally {
        if (pending.current.get(path) === request) pending.current.delete(path);
      }
    },
    [reads, setDirectories, markListingFailure, markListingSuccess],
  );
  const removeDirectory = (path: string) => {
    const belongsToDirectory = (candidate: string) =>
      candidate === path || candidate.startsWith(`${path}/`);
    for (const candidate of pending.current.keys())
      if (belongsToDirectory(candidate)) pending.current.delete(candidate);
    setDirectories(
      (current) => new Map([...current].filter(([candidate]) => !belongsToDirectory(candidate))),
    );
  };
  return { load, removeDirectory };
}
