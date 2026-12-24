import { act, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useState } from 'react';
import { Composer } from './Composer';
import { useAgentDraft } from './draft';
import { agentClient } from '../test/agent';
import {
  attachmentLimit,
  type DraftAttachment,
  type UploadAttachment,
  type UploadedAttachment,
} from './attachments';
import { useComposerAttachments } from './useComposerAttachments';
import { receipt } from './ComposerAttachments.fixture';
import { aPress } from './messagePress.fixture';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('retains ready attachments and text across visits, aborts pending uploads, and isolates viewers', async () => {
  const client = agentClient();
  let pendingSignal: AbortSignal | undefined;
  const upload = vi.fn<UploadAttachment>((file, options) => {
    if (file.name === 'pending.txt') {
      pendingSignal = options.signal;
      return new Promise(() => undefined);
    }
    return Promise.resolve(receipt(file));
  });
  function Visit({ id, viewer = 'owner' }: { id: string; viewer?: string }) {
    const draft = useAgentDraft(client, viewer, id);
    return (
      <Composer
        key={`${viewer}:${id}`}
        draft={draft}
        status="ready"
        running={false}
        busy={false}
        inputAvailability={{ allowed: true }}
        uploadAttachment={upload}
        onSend={vi.fn()}
        onStop={vi.fn()}
      />
    );
  }
  const view = render(<Visit id="agt_1" />);
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Keep my draft' } });
  fireEvent.drop(screen.getByRole('textbox'), {
    dataTransfer: { files: [new File(['a'], 'ready.txt')] },
  });
  await screen.findByText('Ready', { selector: '.composer-attachments__list *' });
  fireEvent.drop(screen.getByRole('textbox'), {
    dataTransfer: { files: [new File(['b'], 'pending.txt')] },
  });
  await waitFor(() => expect(pendingSignal).toBeDefined());
  view.rerender(<Visit id="agt_2" />);
  expect(pendingSignal?.aborted).toBe(true);
  expect(screen.queryByText('ready.txt')).not.toBeInTheDocument();
  expect(screen.getByRole('textbox')).toHaveValue('');
  view.rerender(<Visit id="agt_1" />);
  expect(screen.getByRole('textbox')).toHaveValue('Keep my draft');
  expect(screen.getByText('ready.txt')).toBeInTheDocument();
  expect(await screen.findByText('Upload interrupted. Retry to continue.')).toBeInTheDocument();
  view.rerender(<Visit id="agt_1" viewer="other" />);
  expect(screen.queryByRole('list', { name: 'Attachments' })).not.toBeInTheDocument();
  expect(screen.getByRole('textbox')).toHaveValue('');
});

it.each(['ready', 'uploading'] as const)(
  'restores a %s attachment after the draft hook is destroyed without automatically uploading or sending',
  async (status) => {
    const client = agentClient();
    const upload = vi.fn<UploadAttachment>();
    const send = vi.fn();
    const file = new File(['abc'], 'recover.txt', { type: 'text/plain' });
    const id = `att_${'a'.repeat(64)}`;
    const metadata = { ...receipt(file), id, path: `/home/attachments/agt_1/${id}/recover.txt` };
    const hook = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
    act(() => {
      hook.result.current.setContent('  Explain this file\n');
      hook.result.current.setAttachments([
        { key: 'file-a', file, status, ...(status === 'ready' ? { uploaded: metadata } : {}) },
      ]);
    });
    hook.unmount();
    function Surface() {
      const draft = useAgentDraft(client, 'owner', 'agt_1');
      return (
        <Composer
          draft={draft}
          status="ready"
          running={false}
          busy={false}
          inputAvailability={{ allowed: true }}
          uploadAttachment={upload}
          onSend={send}
          onStop={vi.fn()}
        />
      );
    }
    render(<Surface />);
    expect(screen.getByRole('textbox')).toHaveValue('  Explain this file\n');
    expect(screen.getByText('recover.txt')).toBeInTheDocument();
    expect(upload).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
    if (status === 'uploading') {
      expect(screen.getByText(/Reselect this file/)).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
      fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
      expect(send).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole('button', { name: 'Remove recover.txt' }));
      expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
    } else {
      fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
      expect(send).toHaveBeenCalledWith(expect.stringContaining(metadata.path), aPress);
      expect(upload).not.toHaveBeenCalled();
    }
  },
);

it('reuses only matching interrupted slots when a restored draft is at the attachment limit', async () => {
  const file = new File(['abc'], 'recover.txt', { type: 'text/plain' });
  const description = { name: file.name, size: file.size, mediaType: file.type };
  const keys = ['first', 'second'];
  const placeholders = keys.map((key) => ({
    key,
    description,
    status: 'reselect' as const,
  }));
  const ready = Array.from({ length: attachmentLimit - placeholders.length }, (_, index) => ({
    key: `ready-${String(index)}`,
    description,
    status: 'ready' as const,
  }));
  const original = [...placeholders, ...ready];
  const upload = vi.fn<UploadAttachment>(async (selected) => receipt(selected));
  const hook = renderHook(() => {
    const [attachments, setAttachments] = useState<readonly DraftAttachment[]>(original);
    return useComposerAttachments(
      { content: '', setContent: vi.fn(), attachments, setAttachments },
      upload,
      true,
    );
  });
  const wrongSize = new File(['a'], file.name, { type: file.type });
  const wrongType = new File(['abc'], file.name, { type: 'text/html' });
  for (const different of [wrongSize, wrongType]) {
    act(() => hook.result.current.add([file, different]));
    expect(hook.result.current.items).toBe(original);
    expect(hook.result.current.error).toBe('Attach up to 10 files per message.');
  }
  expect(upload).not.toHaveBeenCalled();

  act(() => hook.result.current.add([file, file]));
  await waitFor(() => expect(hook.result.current.blocked).toBe(false));
  expect(hook.result.current.error).toBeUndefined();
  expect(hook.result.current.items).toHaveLength(attachmentLimit);
  expect(hook.result.current.items.slice(2)).toEqual(ready);
  expect(upload.mock.calls.map(([, options]) => options.idempotencyKey)).toEqual(keys);
});

it('does not mark a completed upload interrupted while its ready update is waiting to render', async () => {
  type Items = readonly import('./attachments').DraftAttachment[];
  const file = new File(['abc'], 'notes.txt');
  let items: Items = [{ key: 'delayed-file', status: 'queued', file }];
  const updates: import('react').SetStateAction<Items>[] = [];
  const setItems = (update: import('react').SetStateAction<Items>) => {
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
