import { ApiError, type DocumentQuota as Snapshot } from '@cma/client';
import type { DocumentsClient } from '../api/documents';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { useDocumentQuery } from '../data/documents/query';

const refreshDelayMs = 3_000;
const refreshAttempts = 5;

export function useDocumentQuota(
  client: DocumentsClient,
  deletedDocumentId: string | undefined,
  revision: number,
  viewer: string,
) {
  const quota = client.quota;
  const { data, error } = useDocumentQuery(
    client,
    ['quota', deletedDocumentId, revision],
    quota ? (signal) => quota({ deletedDocumentId, signal }) : undefined,
    viewer,
    (value, updates) =>
      value?.state === 'ready' && value.reclaim_state === 'pending' && updates <= refreshAttempts
        ? refreshDelayMs
        : false,
  );
  // Older servers can omit the additive endpoint.
  const absent =
    error instanceof ApiError && error.status === 404 && deletedDocumentId === undefined;
  return { snapshot: data, failed: Boolean(error && !absent) };
}

const numbers = new Intl.NumberFormat();

export function DocumentQuota({
  snapshot,
  failed,
  waitingForDeletion,
  onRefresh,
}: {
  readonly snapshot?: Snapshot;
  readonly failed: boolean;
  readonly waitingForDeletion: boolean;
  readonly onRefresh: () => void;
}) {
  if (!snapshot && !failed && !waitingForDeletion) return null;
  if (snapshot?.state === 'disabled' && !waitingForDeletion) return null;
  const refresh = (
    <Button size="sm" onClick={onRefresh}>
      Refresh document usage
    </Button>
  );
  if (!snapshot || snapshot.state !== 'ready')
    return (
      <Alert tone="info" actions={refresh}>
        {waitingForDeletion
          ? 'Document deleted. Quota release has yet to be confirmed.'
          : 'Document usage is unavailable.'}
      </Alert>
    );
  const { document_count, retained_bytes, retained_objects, reclaim_state } = snapshot;
  const pair = ({ used, limit }: { used: number; limit: number }) =>
    `${numbers.format(used)} of ${numbers.format(limit)}`;
  return (
    <Alert tone="info" title="Your document usage" actions={refresh}>
      <p>
        Document slots: {pair(document_count)} · Retained bytes: {pair(retained_bytes)} · Retained
        objects: {pair(retained_objects)}
      </p>
      <p>Maximum size per document: {numbers.format(snapshot.max_document_bytes)} bytes.</p>
      {waitingForDeletion ? (
        <p>
          {reclaim_state === 'released'
            ? 'Quota for the deleted document was released.'
            : 'Document deleted. Quota release has yet to be confirmed.'}
        </p>
      ) : null}
    </Alert>
  );
}
