import { useEffect, useRef, useState } from 'react';
import { DocumentError, type DocumentsClient } from '../api/documents';
import {
  downloadSavedDocument,
  prepareSavedDocumentExport,
  SavedDocumentAccessError,
  SavedDocumentExportError,
} from './savedExport';

const announcements = {
  idle: '',
  pending: 'Preparing saved document download.',
  started: 'Saved document download started.',
  failed: 'Saved document export failed.',
};

export function useSavedDocumentExport({
  client,
  id,
  viewer,
  allowed,
  onAccessLost,
  onError,
}: {
  readonly client: DocumentsClient;
  readonly id: string;
  readonly viewer: string;
  readonly allowed: boolean;
  readonly onAccessLost: () => void;
  readonly onError: (error: string | undefined) => void;
}) {
  const request = useRef<AbortController | undefined>(undefined);
  const [phase, setPhase] = useState<keyof typeof announcements>('idle');
  useEffect(() => () => request.current?.abort(), [client, id, viewer]);
  useEffect(() => {
    if (phase !== 'started' && phase !== 'failed') return;
    const timer = window.setTimeout(() => setPhase('idle'), 3000);
    return () => window.clearTimeout(timer);
  }, [phase]);

  const cancelExport = () => {
    request.current?.abort();
    setPhase('idle');
  };
  const exportSaved = async () => {
    if (!allowed || request.current) return;
    const current = new AbortController();
    request.current = current;
    setPhase('pending');
    onError(undefined);
    try {
      const result = await prepareSavedDocumentExport(client, id, viewer, current.signal);
      if (current.signal.aborted) return;
      downloadSavedDocument(result);
      setPhase('started');
      console.info('Saved document export download started.');
    } catch (cause) {
      if (current.signal.aborted) return;
      const accessLost = cause instanceof SavedDocumentAccessError;
      if (accessLost) onAccessLost();
      const failure = accessLost ? cause.cause : cause;
      console.warn('Saved document export failed.', {
        status: failure instanceof DocumentError ? failure.status : undefined,
        accessLost,
      });
      setPhase('failed');
      onError(
        cause instanceof SavedDocumentExportError
          ? cause.message
          : 'The saved document could not be exported. Reload the document and try again.',
      );
    } finally {
      request.current = undefined;
      if (current.signal.aborted) setPhase((value) => (value === 'pending' ? 'idle' : value));
    }
  };

  return {
    announcement: announcements[phase],
    exporting: phase === 'pending',
    exportSaved,
    cancelExport,
  };
}
