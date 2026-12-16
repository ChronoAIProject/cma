import { isCancelledError, useQueryClient } from '@tanstack/react-query';
import { useId, useMemo, useRef, useSyncExternalStore } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

type FileReadKind = 'standalone-directory' | 'directory' | 'preview' | 'save-access' | 'download';

export function useAgentFileReads(
  api: AgentFilesClient,
  agentId: string,
  viewerId: string | undefined,
) {
  const client = useQueryClient(useResourceQueryClient());
  const { subject, session, epoch, enabled } = useResourceAuthority();
  const observer = useId();
  const source = resourceScopeId(api);
  const lifetime = resourceScopeId(session);
  const owner = subject ?? viewerId ?? observer;
  const ready = enabled && (!subject || !viewerId || subject === viewerId);
  const serial = useRef(0);

  return useMemo(() => {
    // An admitted file read can continue while a refresh holds write access.
    const scope = [owner, 'agent-files', epoch, agentId, source, lifetime, observer];
    const cache = client.getQueryCache();

    async function read<Result>(
      kind: FileReadKind,
      path: string,
      intent: AbortSignal | undefined,
      request: (signal: AbortSignal) => Promise<Result>,
    ) {
      if (!ready) throw new DOMException('File access is being checked.', 'AbortError');
      const authority =
        session && intent ? AbortSignal.any([intent, session]) : (session ?? intent);
      authority?.throwIfAborted();
      // A listing or preview may supersede a pending read of the same path.
      const requestId = kind === 'download' ? resourceScopeId(intent) : ++serial.current;
      const queryKey = [...scope, kind, path, requestId];
      const forget = () => client.removeQueries({ queryKey, exact: true });
      authority?.addEventListener('abort', forget, { once: true });
      try {
        const result = await client.fetchQuery({
          queryKey,
          queryFn: async ({ signal }) => {
            const scoped = authority ? AbortSignal.any([authority, signal]) : signal;
            scoped.throwIfAborted();
            const value = await request(scoped);
            scoped.throwIfAborted();
            return value;
          },
          // The file workspace owns the current result. Release query values
          // immediately so content and downloads do not outlive their request.
          gcTime: Infinity,
          staleTime: 0,
          retry: false,
          networkMode: 'always',
        });
        authority?.throwIfAborted();
        return result;
      } catch (cause) {
        if (isCancelledError(cause))
          throw new DOMException('File read was cancelled.', 'AbortError');
        throw cause;
      } finally {
        authority?.removeEventListener('abort', forget);
        if (client.getQueryState(queryKey)?.fetchStatus !== 'fetching') forget();
      }
    }

    return {
      ready,
      key: JSON.stringify([owner, epoch, agentId, source]),
      progress: {
        subscribe: (notify: () => void) => cache.subscribe(notify),
        snapshot: () => {
          const loading: string[] = [];
          let reading = false;
          for (const { queryKey } of cache.findAll({ queryKey: scope, fetchStatus: 'fetching' })) {
            const kind = queryKey[scope.length];
            const path = queryKey[scope.length + 1];
            if (
              (kind === 'directory' || kind === 'standalone-directory') &&
              typeof path === 'string'
            )
              loading.push(path);
            if (kind === 'preview') reading = true;
          }
          // useSyncExternalStore compares snapshots by identity.
          return JSON.stringify({ loading, reading });
        },
      },
      cancel: (kind: FileReadKind) => client.removeQueries({ queryKey: [...scope, kind] }),
      list: (path: string, signal?: AbortSignal) =>
        read(signal ? 'directory' : 'standalone-directory', path, signal, (scoped) =>
          api.list(agentId, path, { signal: scoped }),
        ),
      content: (path: string, signal?: AbortSignal) =>
        read('preview', path, signal, (scoped) => api.read(agentId, path, { signal: scoped })),
      verifySaveReadAccess: (path: string) =>
        read('save-access', path, undefined, (scoped) =>
          api.read(agentId, path, { signal: scoped }),
        ),
      image: (path: string) =>
        read('preview', path, undefined, (scoped) =>
          api.download(agentId, path, { signal: scoped }),
        ),
      download: (path: string, signal: AbortSignal) =>
        read('download', path, signal, (scoped) => api.download(agentId, path, { signal: scoped })),
    };
  }, [api, agentId, client, epoch, lifetime, observer, owner, ready, session, source]);
}

export function useAgentFileReadProgress(reads: ReturnType<typeof useAgentFileReads>) {
  const { subscribe, snapshot } = reads.progress;
  const serialized = useSyncExternalStore(subscribe, snapshot, snapshot);
  return useMemo(() => {
    const { loading, reading } = JSON.parse(serialized) as { loading: string[]; reading: boolean };
    return { loading: new Set(loading), reading };
  }, [serialized]);
}
