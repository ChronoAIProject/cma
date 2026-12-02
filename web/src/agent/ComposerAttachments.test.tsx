import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useState } from 'react';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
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
import { receipt } from './composerAttachmentFixture';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const attachments = () => within(screen.getByRole('list', { name: 'Attachments' }));

function surface(upload: UploadAttachment, onSend = vi.fn(), allowed = true) {
  return (
    <Composer
      status="ready"
      running={false}
      busy={false}
      inputAvailability={{ allowed }}
      uploadAttachment={upload}
      onSend={onSend}
      onStop={vi.fn()}
    />
  );
}

it('pastes an image, blocks sending until persisted, and hands its preview to the outgoing message immediately', async () => {
  const create = vi.fn(() => 'blob:image');
  const revoke = vi.fn();
  vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: create, revokeObjectURL: revoke }));
  let complete!: (value: UploadedAttachment) => void;
  const upload = vi.fn(
    () =>
      new Promise<UploadedAttachment>((resolve) => {
        complete = resolve;
      }),
  );
  let accept!: () => void;
  const send = vi.fn((_text: string, callback: () => void) => {
    accept = callback;
  });
  render(surface(upload, send));
  const file = new File(['png'], 'pasted.png', { type: 'image/png' });
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.paste(field, { clipboardData: { files: [file] } });
  await waitFor(() => expect(upload).toHaveBeenCalledOnce());
  expect(attachments().getByText('Uploading…')).toBeInTheDocument();
  fireEvent.change(field, { target: { value: 'Explain this image' } });
  fireEvent.keyDown(field, { key: 'Enter' });
  expect(send).not.toHaveBeenCalled();
  await act(async () => complete(receipt(file)));
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  expect(send.mock.calls[0]![0]).toContain('Explain this image');
  expect(send.mock.calls[0]![0]).toContain(receipt(file).path);
  expect(screen.queryByText('pasted.png')).not.toBeInTheDocument();
  expect(field).toHaveValue('');
  act(() => accept());
  expect(field).toHaveValue('');
  expect(screen.queryByRole('list', { name: 'Attachments' })).not.toBeInTheDocument();
  expect(create).toHaveBeenCalledWith(file);
  expect(revoke).toHaveBeenCalledWith('blob:image');
});

it('drops files, retains failed uploads and retries the identical file with the same key', async () => {
  const file = new File(['contents'], 'notes.txt', { type: 'text/plain' });
  const upload = vi
    .fn<UploadAttachment>()
    .mockRejectedValueOnce(new Error('Connection lost. Retry this upload.'))
    .mockResolvedValueOnce(receipt(file));
  const send = vi.fn();
  render(surface(upload, send));
  fireEvent.drop(screen.getByRole('textbox'), { dataTransfer: { files: [file] } });
  expect(await attachments().findByText('Connection lost. Retry this upload.')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  expect(await attachments().findByText('Ready')).toBeInTheDocument();
  expect(upload.mock.calls[1]![0]).toBe(file);
  expect(upload.mock.calls[1]![1].idempotencyKey).toBe(upload.mock.calls[0]![1].idempotencyKey);
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  expect(send.mock.calls[0]![0]).toContain('Please review the attached files.');
  expect(send.mock.calls[0]![0]).toContain(receipt(file).path);
});

it('releases interrupted upload slots on an authority refresh and retries with the original key', async () => {
  const files = ['first', 'second', 'third'].map((name) => new File([name], name + '.txt'));
  const lateReceipts: (() => void)[] = [];
  const upload = vi.fn<UploadAttachment>();
  const interrupted = (file: File) =>
    new Promise<UploadedAttachment>((resolve) => {
      lateReceipts.push(() => resolve(receipt(file)));
    });
  upload
    .mockImplementationOnce(interrupted)
    .mockImplementationOnce(interrupted)
    .mockImplementation(async (file) => receipt(file));
  const view = (epoch: number, ready = true) => (
    <QueryAuthorityEpoch value={epoch}>
      <QueryIdentityReady value={ready}>{surface(upload)}</QueryIdentityReady>
    </QueryAuthorityEpoch>
  );
  const rendered = render(view(0));
  fireEvent.drop(screen.getByRole('textbox'), { dataTransfer: { files } });
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));

  rendered.rerender(view(1, false));
  expect(await screen.findAllByRole('button', { name: 'Retry' })).toHaveLength(2);
  expect(attachments().getByText('Queued')).toBeVisible();
  expect(upload).toHaveBeenCalledTimes(2);
  rendered.rerender(view(1));
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(3));
  expect(upload.mock.calls[0]![1].signal.aborted).toBe(true);
  expect(upload.mock.calls[1]![1].signal.aborted).toBe(true);
  expect(upload.mock.calls[2]![0]).toBe(files[2]);
  expect(await screen.findAllByRole('button', { name: 'Retry' })).toHaveLength(2);
  await act(async () => lateReceipts.forEach((resolve) => resolve()));
  const retries = screen.getAllByRole('button', { name: 'Retry' });
  expect(retries).toHaveLength(2);

  fireEvent.click(retries[0]!);
  fireEvent.click(retries[1]!);
  await waitFor(() => expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled());
  expect(upload).toHaveBeenCalledTimes(5);
  for (const [originalIndex, retryIndex] of [
    [0, 3],
    [1, 4],
  ] as const) {
    const [file, options] = upload.mock.calls[originalIndex]!;
    expect(upload.mock.calls[retryIndex]![0]).toBe(file);
    expect(upload.mock.calls[retryIndex]![1].idempotencyKey).toBe(options.idempotencyKey);
  }
});

it('reads screenshot file items when the clipboard file list is empty', async () => {
  const create = vi.fn(() => 'blob:screenshot');
  vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: create, revokeObjectURL: vi.fn() }));
  const file = new File(['screenshot bytes'], 'image.png', { type: 'image/png' });
  const upload = vi.fn<UploadAttachment>().mockResolvedValue(receipt(file));
  render(surface(upload));
  const consumed = fireEvent.paste(screen.getByRole('textbox'), {
    clipboardData: {
      files: [],
      items: [
        { kind: 'string', getAsFile: () => null },
        { kind: 'file', getAsFile: () => file },
      ],
    },
  });
  expect(consumed).toBe(false);
  expect(screen.getByText('image.png')).toBeInTheDocument();
  expect(await attachments().findByText('Ready')).toBeInTheDocument();
  expect(upload).toHaveBeenCalledExactlyOnceWith(file, expect.any(Object));
  expect(create).toHaveBeenCalledWith(file);
});

it('uploads each transferred file once when both files and items expose it', async () => {
  const file = new File(['contents'], 'notes.txt', { type: 'text/plain' });
  const upload = vi.fn<UploadAttachment>().mockResolvedValue(receipt(file));
  render(surface(upload));
  fireEvent.paste(screen.getByRole('textbox'), {
    clipboardData: {
      files: [file],
      items: [{ kind: 'file', getAsFile: () => file }],
    },
  });
  await attachments().findByText('Ready');
  expect(upload).toHaveBeenCalledOnce();
  expect(screen.getAllByRole('listitem')).toHaveLength(1);
});

it('preserves ordinary text paste and explains when image uploading is unavailable', () => {
  render(
    <Composer
      status="ready"
      running={false}
      busy={false}
      inputAvailability={{ allowed: true }}
      onSend={vi.fn()}
      onStop={vi.fn()}
    />,
  );
  const field = screen.getByRole('textbox');
  expect(
    fireEvent.paste(field, {
      clipboardData: { files: [], items: [{ kind: 'string', getAsFile: () => null }] },
    }),
  ).toBe(true);
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  fireEvent.paste(field, {
    clipboardData: {
      files: [],
      items: [
        { kind: 'file', getAsFile: () => new File(['image'], 'image.png', { type: 'image/png' }) },
      ],
    },
  });
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Attachments are available when this sandbox is ready.',
  );
});

it('cancels a removed upload and ignores its late response', async () => {
  let finish!: (value: UploadedAttachment) => void;
  const upload = vi.fn<UploadAttachment>(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const file = new File(['private'], 'private.txt');
  render(surface(upload));
  fireEvent.change(screen.getByLabelText('Choose attachments'), { target: { files: [file] } });
  await waitFor(() => expect(upload).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole('button', { name: 'Remove private.txt' }));
  expect(upload.mock.calls[0]![1].signal.aborted).toBe(true);
  await act(async () => finish(receipt(file)));
  expect(screen.queryByText('private.txt')).not.toBeInTheDocument();
});

it('enforces file/count bounds and refuses uploads without current input authority', async () => {
  const upload = vi.fn<UploadAttachment>();
  const view = render(surface(upload));
  const huge = new File(['a'], 'huge.bin');
  Object.defineProperty(huge, 'size', { value: 20 * 1024 * 1024 + 1 });
  const field = screen.getByRole('textbox');
  fireEvent.drop(field, { dataTransfer: { files: [huge] } });
  expect(screen.getByRole('alert')).toHaveTextContent('20 MiB');
  fireEvent.drop(field, {
    dataTransfer: { files: Array.from({ length: 11 }, () => new File(['a'], 'file.txt')) },
  });
  expect(screen.getByRole('alert')).toHaveTextContent('10 files');
  view.rerender(surface(upload, vi.fn(), false));
  fireEvent.paste(field, { clipboardData: { files: [new File(['a'], 'file.txt')] } });
  expect(screen.getByRole('alert')).toHaveTextContent('sandbox is ready');
  expect(upload).not.toHaveBeenCalled();
});

it('dismisses a rejected oversized selection while preserving the draft and ready attachments', async () => {
  const file = new File(['notes'], 'notes.txt');
  const huge = new File(['a'], 'huge.bin');
  Object.defineProperty(huge, 'size', { value: 20 * 1024 * 1024 + 1 });
  const upload = vi.fn<UploadAttachment>().mockResolvedValue(receipt(file));
  render(surface(upload));
  const field = screen.getByRole('textbox');
  fireEvent.change(field, { target: { value: 'Keep my message' } });
  fireEvent.drop(field, { dataTransfer: { files: [file] } });
  await attachments().findByText('Ready');
  fireEvent.drop(field, { dataTransfer: { files: [huge] } });
  expect(screen.getByRole('alert')).toHaveTextContent('20 MiB');
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss attachment notice' }));
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(field).toHaveValue('Keep my message');
  expect(screen.getByText('notes.txt')).toBeInTheDocument();
  expect(attachments().getByText('Ready')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  expect(upload).toHaveBeenCalledExactlyOnceWith(file, expect.any(Object));
  fireEvent.drop(field, { dataTransfer: { files: [huge] } });
  expect(screen.getByRole('alert')).toHaveTextContent('20 MiB');
});

it('expires selection notices after five seconds and gives repeated rejections a fresh interval', () => {
  vi.useFakeTimers();
  const upload = vi.fn<UploadAttachment>();
  const huge = new File(['a'], 'huge.bin');
  Object.defineProperty(huge, 'size', { value: 20 * 1024 * 1024 + 1 });
  render(surface(upload));
  const field = screen.getByRole('textbox');
  fireEvent.drop(field, { dataTransfer: { files: [huge] } });
  act(() => vi.advanceTimersByTime(4000));
  fireEvent.drop(field, { dataTransfer: { files: [huge] } });
  act(() => vi.advanceTimersByTime(1000));
  expect(screen.getByRole('alert')).toHaveTextContent('20 MiB');
  act(() => vi.advanceTimersByTime(3999));
  expect(screen.getByRole('alert')).toHaveTextContent('20 MiB');
  act(() => vi.advanceTimersByTime(1));
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  act(() => vi.advanceTimersByTime(200));
  expect(screen.queryByText('Each attachment must be 20 MiB or smaller.')).not.toBeInTheDocument();
  expect(upload).not.toHaveBeenCalled();
});

it('keeps failed uploads and their retry actions after a selection notice expires', async () => {
  const file = new File(['notes'], 'notes.txt');
  const upload = vi
    .fn<UploadAttachment>()
    .mockRejectedValue(new Error('Upload failed. Try again.'));
  render(surface(upload));
  const field = screen.getByRole('textbox');
  fireEvent.drop(field, { dataTransfer: { files: [file] } });
  await attachments().findByText('Upload failed. Try again.');
  vi.useFakeTimers();
  fireEvent.drop(field, {
    dataTransfer: { files: Array.from({ length: 10 }, () => new File(['a'], 'extra.txt')) },
  });
  expect(screen.getByRole('alert')).toHaveTextContent('10 files');
  act(() => vi.advanceTimersByTime(5000));
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.getByText('notes.txt')).toBeInTheDocument();
  expect(attachments().getByText('Upload failed. Try again.')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Retry' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  expect(upload).toHaveBeenCalledOnce();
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
  await attachments().findByText('Ready');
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
  expect(
    await attachments().findByText('Upload interrupted. Retry to continue.'),
  ).toBeInTheDocument();
  view.rerender(<Visit id="agt_1" viewer="other" />);
  expect(screen.queryByRole('list', { name: 'Attachments' })).not.toBeInTheDocument();
  expect(screen.getByRole('textbox')).toHaveValue('');
});

it('limits concurrent uploads to two and drains the queue after completion', async () => {
  const finish: (() => void)[] = [];
  const upload = vi.fn<UploadAttachment>(
    (file) =>
      new Promise((resolve) => {
        finish.push(() => resolve(receipt(file)));
      }),
  );
  render(surface(upload));
  fireEvent.drop(screen.getByRole('textbox'), {
    dataTransfer: { files: [1, 2, 3].map((id) => new File(['a'], `${String(id)}.txt`)) },
  });
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));
  expect(attachments().getByText('Queued')).toBeInTheDocument();
  await act(async () => finish[0]!());
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(3));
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
      expect(send).toHaveBeenCalledWith(
        expect.stringContaining(metadata.path),
        expect.any(Function),
      );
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
