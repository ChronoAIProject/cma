import { useEffect, useState } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { useAgentFileReads } from '../agentFiles/reads';

export function useMessageMedia(
  files: AgentFilesClient,
  agentId: string,
  path: string,
  type: string,
  visible: boolean,
  attempt: number,
) {
  const reads = useAgentFileReads(files, agentId, undefined, true);
  const key = JSON.stringify([reads.key, path, type, attempt]);
  const [result, setResult] = useState<{ reads: typeof reads; key: string; url?: string }>();
  useEffect(() => {
    if (!visible || !reads.ready) return;
    const request = new AbortController();
    let url: string | undefined;
    void reads
      .download(path, request.signal)
      .then((blob) => {
        if (request.signal.aborted) return;
        url = URL.createObjectURL(new Blob([blob], { type }));
        setResult({ reads, key, url });
      })
      .catch(() => {
        if (!request.signal.aborted) setResult({ reads, key });
      });
    return () => {
      request.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [key, path, reads, type, visible]);
  const current =
    visible && reads.ready && result?.reads === reads && result.key === key ? result : undefined;
  return { url: current?.url, failed: current !== undefined && current.url === undefined };
}
