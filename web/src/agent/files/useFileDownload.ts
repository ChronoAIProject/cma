import type { AgentFileEntry, AgentFilesClient } from '../../api/agentFiles';
import { saveAgentDownload } from '../saveDelivery';
import { useLayoutEffect, useRef, useState } from 'react';

function useDownloadInterruption(
  reportLocal: (message: string) => void,
  beginDownload?: () => (message: string) => void,
) {
  const route = useRef({ mounted: false, sharedComputerOpen: false });
  useLayoutEffect(() => {
    route.current = { mounted: true, sharedComputerOpen: beginDownload !== undefined };
    return () => {
      route.current.mounted = false;
    };
  }, [beginDownload]);

  return (signal: AbortSignal) => {
    const reportToConsole = beginDownload?.();
    const onAbort = () => {
      const message = 'Download was interrupted. Try downloading the file again.';
      if (reportToConsole && route.current.sharedComputerOpen) reportToConsole(message);
      else if (route.current.mounted) reportLocal(message);
    };
    if (signal.aborted) onAbort();
    else signal.addEventListener('abort', onAbort, { once: true });
    return () => signal.removeEventListener('abort', onAbort);
  };
}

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
