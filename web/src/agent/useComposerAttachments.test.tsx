import { act, renderHook } from '@testing-library/react';
import type { SetStateAction } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type { DraftAttachment, UploadAttachment, UploadedAttachment } from './attachments';
import { receipt } from './composerAttachmentFixture';
import { useComposerAttachments } from './useComposerAttachments';

afterEach(() => vi.useRealTimers());

it('clears a selection notice on a valid add and cancels its dismissal timer on unmount', async () => {
  vi.useFakeTimers();
  const file = new File(['notes'], 'notes.txt');
  const upload = vi.fn<UploadAttachment>().mockResolvedValue(receipt(file));
  const { result, unmount } = renderHook(() => useComposerAttachments(undefined, upload, true));
  const tooMany = Array.from({ length: 11 }, () => file);
  act(() => result.current.add(tooMany));
  expect(result.current.error).toContain('10 files');
  expect(vi.getTimerCount()).toBe(1);
  await act(async () => result.current.add([file]));
  expect(result.current.error).toBeUndefined();
  expect(vi.getTimerCount()).toBe(0);
  expect(result.current.items[0]?.status).toBe('ready');
  act(() => result.current.add(tooMany));
  expect(vi.getTimerCount()).toBe(1);
  unmount();
  expect(vi.getTimerCount()).toBe(0);
});

it('does not mark a completed upload interrupted while its ready update is waiting to render', async () => {
  type Items = readonly DraftAttachment[];
  const file = new File(['abc'], 'notes.txt');
  let items: Items = [{ key: 'delayed-file', status: 'queued', file }];
  const updates: SetStateAction<Items>[] = [];
  const setItems = (update: SetStateAction<Items>) => {
    updates.push(update);
  };
  let finish!: (value: UploadedAttachment) => void;
  const upload = vi.fn<UploadAttachment>(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const hook = renderHook(
    ({ files }: { files: Items }) =>
      useComposerAttachments(
        {
          content: '',
          setContent: vi.fn(),
          attachments: files,
          setAttachments: setItems,
        },
        upload,
        true,
      ),
    { initialProps: { files: items } },
  );
  await act(async () => {});
  const apply = () => {
    for (const update of updates.splice(0))
      items = typeof update === 'function' ? update(items) : update;
    hook.rerender({ files: items });
  };
  act(apply);
  await act(async () => finish(receipt(file)));
  // Another render can commit the uploading state before the completion update.
  hook.rerender({ files: [...items] });
  act(apply);
  expect(hook.result.current.items[0]?.status).toBe('ready');
  expect(upload).toHaveBeenCalledOnce();
});
