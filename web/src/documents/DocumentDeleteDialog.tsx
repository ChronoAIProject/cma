import { useState } from 'react';
import {
  DocumentError,
  type DocumentsClient,
  type DocumentView,
  type DocumentDeletionReceipt,
} from '../api/documents';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

import { useDocumentCommand, useDocumentRequest } from '../data/documents/requests';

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
  const request = useDocumentRequest(client, document.id);
  const [phase, setPhase] = useState<'idle' | 'pending' | 'uncertain' | 'refused'>('idle');
  const busy = phase === 'pending';
  const runDelete = useDocumentCommand<DocumentDeletionReceipt>();
  const remove = async () => {
    if (phase === 'refused') return;
    const controller = request.begin();
    if (!controller) return;
    setPhase('pending');
    try {
      const receipt = await runDelete(
        (options) => client.delete(document.id, document.revision, options),
        controller.signal,
        key,
      );
      if (!controller.signal.aborted) onDeleted(receipt.id);
    } catch (cause) {
      if (controller.signal.aborted) return;
      const status = cause instanceof DocumentError ? cause.status : undefined;
      console.warn('Document deletion did not return a receipt.', { status });
      setPhase(status && status >= 400 && status < 500 && status !== 408 ? 'refused' : 'uncertain');
    } finally {
      controller.finish();
    }
  };
  return (
    <Modal
      open
      title="Delete document?"
      focusHeadingOnOpen
      dismissible={!busy}
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      footer={
        <>
          <Button variant="outline" disabled={busy} onClick={onClose}>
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
