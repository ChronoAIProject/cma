import { useEffect, useRef, useState } from 'react';
import { DocumentError, type DocumentsClient, type DocumentView } from '../api/documents';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

export function DocumentDeleteDialog({
  client,
  document,
  onClose,
  onDeleted,
  getReturnFocus,
}: {
  readonly client: DocumentsClient;
  readonly document: DocumentView;
  readonly onClose: () => void;
  readonly getReturnFocus?: () => HTMLElement | null;
  readonly onDeleted: (id: string) => void;
}) {
  const [key] = useState(() => crypto.randomUUID());
  const request = useRef<AbortController | null>(null);
  const [phase, setPhase] = useState<'idle' | 'pending' | 'uncertain' | 'refused'>('idle');
  const busy = phase === 'pending';
  useEffect(() => () => request.current?.abort(), []);
  const remove = async () => {
    if (request.current || phase === 'refused') return;
    const controller = new AbortController();
    request.current = controller;
    setPhase('pending');
    try {
      const receipt = await client.delete(document.id, document.revision, {
        idempotencyKey: key,
        signal: controller.signal,
      });
      if (!controller.signal.aborted) onDeleted(receipt.id);
    } catch (cause) {
      if (controller.signal.aborted) return;
      const status = cause instanceof DocumentError ? cause.status : undefined;
      console.warn('Document deletion did not return a receipt.', { status });
      setPhase(status && status >= 400 && status < 500 && status !== 408 ? 'refused' : 'uncertain');
    } finally {
      request.current = null;
    }
  };
  return (
    <Modal
      open
      title="Delete document?"
      dismissible={!busy}
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>
            Close
          </Button>
          <Button
            variant="danger"
            aria-disabled={busy || phase === 'refused'}
            onClick={() => void remove()}
          >
            {busy ? 'Deleting…' : phase === 'uncertain' ? 'Retry deletion' : 'Delete document'}
          </Button>
        </>
      }
    >
      <p>Delete “{document.title}”? This cannot be undone. Releasing its quota may take time.</p>
      {phase === 'refused' ? (
        <Alert tone="error">
          Deletion was refused. Close this dialog and refresh Artifacts before trying again.
        </Alert>
      ) : null}
      {phase === 'uncertain' ? (
        <Alert tone="warning">
          Deletion could not be confirmed. Retry the same request to check the result.
        </Alert>
      ) : null}
    </Modal>
  );
}
