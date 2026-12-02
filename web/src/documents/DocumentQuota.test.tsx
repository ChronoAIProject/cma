import { ApiError, type DocumentQuota as QuotaSnapshot } from '@cma/client';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type { DocumentsClient } from '../api/documents';
import { DocumentQuota, useDocumentQuota } from './DocumentQuota';

const pending: QuotaSnapshot = {
  state: 'ready',
  deletion_available: true,
  max_document_bytes: 100,
  document_count: { used: 1, limit: 1 },
  retained_bytes: { used: 50, limit: 100 },
  retained_objects: { used: 1, limit: 5 },
  reclaim_state: 'pending',
};

function QuotaFixture({ client }: { readonly client: DocumentsClient }) {
  const [revision, setRevision] = useState(0);
  const quota = useDocumentQuota(client, 'deleted', revision, 'owner');
  return (
    <DocumentQuota
      {...quota}
      waitingForDeletion
      onRefresh={() => setRevision((current) => current + 1)}
    />
  );
}

afterEach(() => vi.useRealTimers());
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

it('stops polling after a settled failure and lets explicit Refresh recover', async () => {
  vi.useFakeTimers();
  const quota = vi
    .fn()
    .mockResolvedValueOnce(pending)
    .mockRejectedValue(new ApiError(503, 'Unavailable'));
  render(<QuotaFixture client={{ quota } as unknown as DocumentsClient} />);
  await advance(0);
  await advance(3000);
  expect(quota).toHaveBeenCalledTimes(2);
  await advance(30_000);
  expect(quota).toHaveBeenCalledTimes(2);

  quota.mockResolvedValue({ ...pending, reclaim_state: 'released' });
  fireEvent.click(screen.getByRole('button', { name: 'Refresh document usage' }));
  await advance(0);
  expect(quota).toHaveBeenCalledTimes(3);
  expect(screen.getByText('Quota for the deleted document was released.')).toBeVisible();
});

it('honors the Retry-After floor across an explicit Refresh', async () => {
  vi.useFakeTimers();
  const quota = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(429, 'Rate limited', undefined, undefined, 10_000))
    .mockResolvedValue({ ...pending, reclaim_state: 'released' });
  render(<QuotaFixture client={{ quota } as unknown as DocumentsClient} />);
  await advance(0);
  fireEvent.click(screen.getByRole('button', { name: 'Refresh document usage' }));
  await advance(9999);
  expect(quota).toHaveBeenCalledOnce();
  await advance(1);
  expect(quota).toHaveBeenCalledTimes(2);
  expect(screen.getByText('Quota for the deleted document was released.')).toBeVisible();
});
