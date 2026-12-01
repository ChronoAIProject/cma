import { useEffect, useState } from 'react';
import { ApiError, type DocumentQuota as Snapshot } from '@cma/client';
import type { DocumentsClient } from '../api/documents';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';

const refreshDelayMs = 3_000;
const refreshAttempts = 5;

export function useDocumentQuota(
  client: DocumentsClient,
  deletedDocumentId: string | undefined,
  revision: number,
) {
  const [result, setResult] = useState<{
    deletedDocumentId?: string;
    snapshot?: Snapshot;
    failed: boolean;
  }>();
  useEffect(() => {
    const quota = client.quota;
    if (!quota) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = async (attempt: number) => {
      try {
        const next = await quota({ deletedDocumentId, signal: controller.signal });
        if (controller.signal.aborted) return;
        setResult({ deletedDocumentId, snapshot: next, failed: false });
        if (next.state === 'ready' && next.reclaim_state === 'pending' && attempt < refreshAttempts)
          timer = setTimeout(() => void read(attempt + 1), refreshDelayMs);
      } catch (cause) {
        if (controller.signal.aborted) return;
        const status = cause instanceof ApiError ? cause.status : undefined;
        // Older servers can omit the additive endpoint.
        setResult({
          deletedDocumentId,
          failed: status !== 404 || deletedDocumentId !== undefined,
        });
        console.warn('Document quota could not be read.', { status });
      }
    };
    void read(0);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [client, deletedDocumentId, revision]);
  return result?.deletedDocumentId === deletedDocumentId && result
    ? { snapshot: result.snapshot, failed: result.failed }
    : { failed: false };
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
