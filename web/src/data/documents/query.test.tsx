import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { DocumentError, type DocumentsClient } from '../../api/documents';
import { client, id, view } from '../../documents/DocumentPage.testFixture';
import { useDocumentDetail } from './query';

it('hides the retained document during a viewer change and avoids a source read after denial', async () => {
  const read = vi
    .fn()
    .mockResolvedValueOnce(view)
    .mockRejectedValueOnce(new DocumentError('Denied', 403));
  const api = client({ read });
  const hook = renderHook(
    ({ owner, revision }) => useDocumentDetail(api, id, owner, undefined, revision, true),
    {
      initialProps: { owner: 'former', revision: 0 },
    },
  );
  expect(hook.result.current.pending).toBe(true);
  await waitFor(() => expect(hook.result.current.data?.document).toEqual(view));
  hook.rerender({ owner: 'current', revision: 0 });
  expect(hook.result.current).toMatchObject({ data: undefined, pending: true });
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 403 }));
  expect(api.source).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(2);
});

it('cancels a document metadata read on unmount before fetching its late source revision', async () => {
  let finish!: (value: typeof view) => void;
  const read = vi.fn<DocumentsClient['read']>().mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const api = client({ read });
  const hook = renderHook(() => useDocumentDetail(api, id, 'viewer', undefined, 1, true));
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  hook.unmount();
  expect(read.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish(view));
  expect(api.source).not.toHaveBeenCalled();
});
