import type { AgentFileEntry, AgentFilesClient } from '../../api/agentFiles';
import { saveAgentDownload } from '../saveDelivery';
import { useState } from 'react';
import { useDownloadInterruption } from './useDownloadInterruption';

export function useFileDownload({
  client,
  agentId,
  run,
  markRuntimeReady,
  setNotice,
  setError,
  beginDownload,
}: {
  client: AgentFilesClient;
  agentId: string;
  run: (action: (signal: AbortSignal) => Promise<void>, download: boolean) => Promise<void>;
  markRuntimeReady: () => void;
  setNotice: (value?: string) => void;
  setError: (message: string) => void;
  beginDownload?: () => (message: string) => void;
}) {
  const [downloading, setDownloading] = useState(false);
  const beginInterruptionNotice = useDownloadInterruption(setError, beginDownload);
  const download = (file: AgentFileEntry) =>
    void run(async (signal) => {
      const finishInterruption = beginInterruptionNotice(signal);
      setDownloading(true);
      setNotice(undefined);
      try {
        const blob = await client.download(agentId, file.path, { signal });
        signal.throwIfAborted();
        markRuntimeReady();
        saveAgentDownload(blob, file.name);
      } finally {
        finishInterruption();
        setDownloading(false);
      }
    }, true);
  return { download, downloading };
}
