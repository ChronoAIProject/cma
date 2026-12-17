import type { AgentFileEntry } from '../../api/agentFiles';
import { saveAgentDownload } from '../saveDelivery';
import { useDownloadInterruption } from './useDownloadInterruption';

export function useFileDownload({
  read,
  run,
  markRuntimeReady,
  setNotice,
  setError,
  beginDownload,
}: {
  read: (path: string, signal: AbortSignal) => Promise<Blob>;
  run: (action: (signal: AbortSignal) => Promise<void>, download: boolean) => Promise<void>;
  markRuntimeReady: () => void;
  setNotice: (value?: string) => void;
  setError: (message: string) => void;
  beginDownload?: () => (message: string) => void;
}) {
  const beginInterruptionNotice = useDownloadInterruption(setError, beginDownload);
  const download = (file: AgentFileEntry) =>
    void run(async (signal) => {
      const finishInterruption = beginInterruptionNotice(signal);
      setNotice(undefined);
      try {
        const blob = await read(file.path, signal);
        signal.throwIfAborted();
        markRuntimeReady();
        saveAgentDownload(blob, file.name);
      } finally {
        finishInterruption();
      }
    }, true);
  return download;
}
