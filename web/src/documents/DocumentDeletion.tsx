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

import {
  useDocumentCommand,
  useDocumentOperation,
  useDocumentRequest,
} from '../data/documents/requests';

type DeleteIntent = { id: string; title: string; revision: number; key: string };

export function DocumentDeletion({
  client,
  document,
  disabled,
  onDeleted,
  onReload,
}: {
  readonly client: DocumentsClient;
  readonly document: DocumentView;
  readonly disabled: boolean;
  readonly onDeleted: () => void;
  readonly onReload: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [intent, setIntent] = useState<DeleteIntent>();
  const { isPending: busy, mutateAsync: perform } = useDocumentOperation();
  const [error, setError] = useState<string>();
  const [refused, setRefused] = useState(false);
  const request = useDocumentRequest(client, document.id);
  const runDelete = useDocumentCommand<DocumentDeletionReceipt>();

  const close = () => {
    if (request.pending()) return;
    setOpen(false);
  };

  const confirm = async () => {
    if (request.pending() || refused || document.access !== 'owner' || !intent) return;
    if (!error && (disabled || intent.revision !== document.revision)) {
      setRefused(true);
      setError('The document changed. Reload it and confirm deletion again.');
      return;
    }
    const current = request.begin();
    if (!current) return;
    setError(undefined);
    await perform(async () => {
      try {
        await runDelete(
          (options) => client.delete(intent.id, intent.revision, options),
          current.signal,
          intent.key,
        );
        if (!current.signal.aborted) {
          setOpen(false);
          setIntent(undefined);
          onDeleted();
        }
      } catch (cause) {
        if (!current.signal.aborted) {
          const status = cause instanceof DocumentError ? cause.status : undefined;
          const definitive =
            status !== undefined && [400, 401, 403, 404, 409, 422].includes(status);
          console.warn('Document deletion could not be confirmed.', { status });
          setRefused(definitive);
          setError(
            definitive
              ? 'Deletion was not confirmed. Reload the document before trying again.'
              : 'Deletion has not been confirmed. Retry the same request.',
          );
        }
      } finally {
        current.finish();
      }
    });
  };

  return (
    <>
      <Button
        size="sm"
        variant="danger"
        disabled={disabled}
        onClick={() => {
          if (!intent || !error) {
            setIntent({
              id: document.id,
              revision: document.revision,
              title: document.title,
              key: crypto.randomUUID(),
            });
            setError(undefined);
            setRefused(false);
          }
          setOpen(true);
        }}
      >
        Delete document
      </Button>
      <Modal
        open={open}
        title="Delete document?"
        focusHeadingOnOpen
        dismissible={!busy}
        recoverFocusOnContentChange
        onClose={close}
        footer={
          <>
            <Button variant="outline" disabled={busy} onClick={close}>
              Cancel
            </Button>
            {refused ? (
              <Button
                variant="outline"
                disabled={busy}
                onClick={() => {
                  close();
                  onReload();
                }}
              >
                Reload latest
              </Button>
            ) : (
              <Button variant="danger" disabled={busy} onClick={() => void confirm()}>
                {busy ? 'Deleting…' : error ? 'Retry deletion' : 'Delete document'}
              </Button>
            )}
          </>
        }
      >
        <p>Delete “{intent?.title}”? People with access and share links will lose access to it.</p>
        {error ? <Alert tone="error">{error}</Alert> : null}
      </Modal>
    </>
  );
}
