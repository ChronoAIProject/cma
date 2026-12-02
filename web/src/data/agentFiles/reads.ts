import { useQueryClient } from '@tanstack/react-query';
import { useId, useMemo } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

export function useAgentFileReads(
  api: AgentFilesClient,
  agentId: string,
  viewerId: string | undefined,
  readOnly: boolean,
) {
  const client = useQueryClient(useResourceQueryClient());
  const { subject, session, epoch, enabled } = useResourceAuthority();
  const observer = useId();
  const source = resourceScopeId(api);
  const lifetime = resourceScopeId(session);
  const owner = subject ?? viewerId ?? observer;
  const ready = enabled && (!subject || !viewerId || subject === viewerId);
  const scope = useMemo(
    () => [owner, 'agent-files', epoch, agentId, source, lifetime, observer, readOnly] as const,
    [owner, epoch, agentId, source, lifetime, observer, readOnly],
  );

  return useMemo(() => {
    async function read<Result>(
      kind: 'directory' | 'content' | 'download',
      path: string,
      intent: AbortSignal,
      request: (signal: AbortSignal) => Promise<Result>,
    ) {
      if (!ready) throw new DOMException('File access is being checked.', 'AbortError');
      const authority = session ? AbortSignal.any([intent, session]) : intent;
      authority.throwIfAborted();
      const queryKey = [...scope, kind, path, resourceScopeId(intent)];
      const forget = () => client.removeQueries({ queryKey, exact: true });
      authority.addEventListener('abort', forget, { once: true });
      try {
        const result = await client.fetchQuery({
          queryKey,
          queryFn: async ({ signal }) => {
            const scoped = AbortSignal.any([authority, signal]);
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
        authority.throwIfAborted();
        return result;
      } finally {
        authority.removeEventListener('abort', forget);
        forget();
      }
    }

    return {
      ready,
      key: JSON.stringify([owner, epoch, agentId, source]),
      list: (path: string, signal: AbortSignal) =>
        read('directory', path, signal, (scoped) => api.list(agentId, path, { signal: scoped })),
      content: (path: string, signal: AbortSignal) =>
        read('content', path, signal, (scoped) => api.read(agentId, path, { signal: scoped })),
      download: (path: string, signal: AbortSignal) =>
        read('download', path, signal, (scoped) => api.download(agentId, path, { signal: scoped })),
    };
  }, [api, agentId, client, epoch, owner, ready, scope, session, source]);
}
