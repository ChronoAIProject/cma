import { ApiError } from '@cma/client';
import { act, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentFilesClient } from '../../api/agentFiles';
import { renderHookWithQueryClient } from '../../test/query';
import { QueryIdentityProvider } from '../QueryIdentityProvider';
import { useAttachmentPreview } from './attachment';

const file = new Blob(['image']);

it.each([
  { size: 5, mime: 'image/png' },
  { size: 4, mime: undefined },
])(
  'publishes a preview only when the declared size matches the fetched file',
  async ({ size, mime }) => {
    let respond!: (value: Blob) => void;
    const download = vi.fn(
      () =>
        new Promise<Blob>((resolve) => {
          respond = resolve;
        }),
    );
    const files = { download } as unknown as AgentFilesClient;
    const hook = renderHookWithQueryClient(() =>
      useAttachmentPreview(files, 'agent', 'file', 'image/png', size),
    );
    expect(hook.result.current).toBeUndefined();
    await waitFor(() => expect(download).toHaveBeenCalledOnce());
    await act(async () => respond(file));
    await waitFor(() => expect(hook.result.current).not.toBeUndefined());
    if (mime) expect(hook.result.current?.type).toBe(mime);
    else expect(hook.result.current).toBeNull();
  },
);

it.each([403, 503])(
  'clears a stale attachment on HTTP %i and recovers after a fresh read',
  async (status) => {
    const download = vi
      .fn()
      .mockResolvedValueOnce(file)
      .mockRejectedValueOnce(new ApiError(status, 'Fixture unavailable'))
      .mockResolvedValueOnce(file);
    const files = { download } as unknown as AgentFilesClient;
    const hook = renderHookWithQueryClient(
      ({ path }) => useAttachmentPreview(files, 'agent', path, 'image/png', 5),
      { initialProps: { path: 'file' } },
    );
    await waitFor(() => expect(hook.result.current?.type).toBe('image/png'));
    act(() => window.dispatchEvent(new Event('focus')));
    await waitFor(() => expect(hook.result.current).toBeNull());
    hook.rerender({ path: 'replacement' });
    await waitFor(() => expect(hook.result.current?.type).toBe('image/png'));
    expect(download).toHaveBeenCalledTimes(3);
  },
);

it('aborts an unmounted attachment read before a late result can publish', async () => {
  let respond!: (value: Blob) => void;
  const download = vi.fn<AgentFilesClient['download']>(
    () =>
      new Promise((resolve) => {
        respond = resolve;
      }),
  );
  const files = { download } as unknown as AgentFilesClient;
  const hook = renderHookWithQueryClient(() =>
    useAttachmentPreview(files, 'agent', 'file', 'image/png', 5),
  );
  await waitFor(() => expect(download).toHaveBeenCalledOnce());
  const signal = download.mock.calls[0]?.[2]?.signal;
  expect(signal?.aborted).toBe(false);
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(file));
  expect(hook.result.current).toBeUndefined();
});

it('clears a preview on authorization epoch changes', async () => {
  let respond!: (value: Blob) => void;
  const download = vi
    .fn()
    .mockResolvedValueOnce(file)
    .mockImplementation(
      () =>
        new Promise<Blob>((resolve) => {
          respond = resolve;
        }),
    );
  const files = { download } as unknown as AgentFilesClient;
  function Preview() {
    const preview = useAttachmentPreview(files, 'agent', 'file', 'image/png', 5);
    return <output>{preview?.type ?? 'loading'}</output>;
  }
  const view = render(
    <QueryIdentityProvider epoch={0}>
      <Preview />
    </QueryIdentityProvider>,
  );
  await screen.findByText('image/png');
  view.rerender(
    <QueryIdentityProvider epoch={1}>
      <Preview />
    </QueryIdentityProvider>,
  );
  expect(screen.getByText('loading')).toBeVisible();
  await waitFor(() => expect(download).toHaveBeenCalledTimes(2));
  await act(async () => respond(file));
  await screen.findByText('image/png');
});
