import { ApiError } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentFilesClient } from '../../api/agentFiles';
import { useAgentFileReadProgress, useAgentFileReads } from './reads';

function fixture() {
  const list = vi.fn<AgentFilesClient['list']>();
  const api: AgentFilesClient = {
    list,
    read: vi.fn(),
    download: vi.fn(),
    write: vi.fn(),
    remove: vi.fn(),
  };
  const hook = renderHook(
    ({ viewer }) => {
      const reads = useAgentFileReads(api, 'agent', viewer, false);
      return { reads, progress: useAgentFileReadProgress(reads) };
    },
    { initialProps: { viewer: 'original' } },
  );
  return { ...hook, list };
}

it('exposes directory progress and returns an empty listing only on explicit retry', async () => {
  const hook = fixture();
  let fail!: (error: Error) => void;
  hook.list
    .mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          fail = reject;
        }),
    )
    .mockResolvedValueOnce([]);
  const pending = hook.result.current.reads.list('/example');
  const rejected = expect(pending).rejects.toMatchObject({ status: 503 });
  await waitFor(() => expect(hook.result.current.progress.loading.has('/example')).toBe(true));
  await act(async () => fail(new ApiError(503, 'Unavailable')));
  await rejected;
  await waitFor(() => expect(hook.result.current.progress.loading.size).toBe(0));
  expect(hook.list).toHaveBeenCalledOnce();
  await act(async () => {
    await expect(hook.result.current.reads.list('/example')).resolves.toEqual([]);
  });
  expect(hook.list.mock.calls.map(([agent, path]) => [agent, path])).toEqual([
    ['agent', '/example'],
    ['agent', '/example'],
  ]);
});

it('isolates the next viewer’s progress and fences late results from a cancelled request', async () => {
  const hook = fixture();
  const lifetime = new AbortController();
  let finish!: (items: []) => void;
  hook.list.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const pending = hook.result.current.reads.list('/previous', lifetime.signal);
  const rejected = expect(pending).rejects.toMatchObject({ name: 'AbortError' });
  await waitFor(() => expect(hook.result.current.progress.loading.has('/previous')).toBe(true));
  hook.rerender({ viewer: 'next' });
  expect(hook.result.current.progress.loading.size).toBe(0);
  hook.unmount();
  lifetime.abort();
  expect(hook.list.mock.calls[0]?.[2]?.signal?.aborted).toBe(true);
  await act(async () => finish([]));
  await rejected;
});
