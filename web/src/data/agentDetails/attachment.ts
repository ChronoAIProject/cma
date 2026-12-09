import { useMemo } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { useResourceQuery } from '../resourceQuery';

export function useAttachmentPreview(
  files: AgentFilesClient | undefined,
  agentId: string | undefined,
  path: string | undefined,
  mediaType: string | undefined,
  size: number | undefined,
) {
  const read = useMemo(() => {
    if (!agentId || !files || !path || !mediaType || size === undefined) return undefined;
    return async (signal: AbortSignal) => {
      const blob = await files.download(agentId, path, { signal });
      return { value: blob.size === size ? blob.slice(0, size, mediaType) : null };
    };
  }, [agentId, files, path, mediaType, size]);
  const { state } = useResourceQuery(files, {
    key: ['attachment-image', agentId ?? null, path ?? null, mediaType ?? null, size ?? null],
    read,
    observerOwned: true,
  });
  if (state.status === 'ready') return state.value;
  if (state.status === 'error') return null;
}
