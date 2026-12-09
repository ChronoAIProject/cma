import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../../api/client';
import { testClient } from '../../test/client';
import { useOriginalRequestRead } from './originalRequest';

const identity = {
  viewerId: 'viewer',
  authEpoch: 1,
  agentId: 'agent',
  sandboxId: 'sandbox',
  workspaceId: 'workspace',
  worktreeId: 'worktree',
};
const payload = {
  kind: 'ready',
  agentId: 'agent',
  text: 'Exact fixture text',
  source: 'admitted-first-task',
  turnSequence: null,
} as const;
type Reader = NonNullable<CmaWebClient['readAgentOriginalRequest']>;

it('reads only on demand and lets the caller retry a response failure on the same Agent', async () => {
  const read = vi
    .fn<Reader>()
    .mockRejectedValueOnce(new ApiError(503, 'Try again'))
    .mockResolvedValueOnce(payload)
    .mockRejectedValueOnce(new ApiError(403, 'Denied'));
  const client = testClient({ readAgentOriginalRequest: read });
  const hook = renderHook(() => useOriginalRequestRead(client, identity));
  expect(read).not.toHaveBeenCalled();
  await expect(hook.result.current.read?.()).rejects.toMatchObject({ status: 503 });
  expect(read).toHaveBeenCalledTimes(1);
  await expect(hook.result.current.read?.()).resolves.toEqual(payload);
  await expect(hook.result.current.read?.()).rejects.toMatchObject({ status: 403 });
  expect(read.mock.calls.map(([id]) => id)).toEqual(['agent', 'agent', 'agent']);
});

it('cancels the initiating read and refuses its late text', async () => {
  let finish!: (value: typeof payload) => void;
  const read = vi.fn<Reader>().mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const client = testClient({ readAgentOriginalRequest: read });
  const hook = renderHook(() => useOriginalRequestRead(client, identity));
  const pending = hook.result.current.read!();
  const rejected = expect(pending).rejects.toBeDefined();
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  act(hook.result.current.cancel);
  expect(read.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  hook.unmount();
  await act(async () => finish(payload));
  await rejected;
});
