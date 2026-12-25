import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { QueryIdentityReady } from '../data/queryIdentity';
import type { UploadAttachment, UploadedAttachment } from './attachments';
import { Composer } from './Composer';
import { aPress } from './messagePress.fixture';

it('offers a retry with the original upload key after a pending read authority refresh', async () => {
  const file = new File(['note'], 'note.txt', { type: 'text/plain' });
  const recovered: UploadedAttachment = {
    id: 'att_recovered',
    agentId: 'agt_fixture',
    name: file.name,
    path: '/home/attachments/agt_fixture/att_recovered/note.txt',
    size: file.size,
    mediaType: file.type,
    sha256: 'a'.repeat(64),
  };
  let receiveLateReceipt!: (value: UploadedAttachment) => void;
  const send = vi.fn();
  const upload = vi
    .fn<UploadAttachment>(async () => recovered)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          receiveLateReceipt = resolve;
        }),
    );
  const surface = (ready: boolean) => (
    <QueryIdentityReady value={ready}>
      <Composer
        status="ready"
        running={false}
        busy={false}
        inputAvailability={{ allowed: true }}
        onSend={send}
        onStop={vi.fn()}
        uploadAttachment={upload}
      />
    </QueryIdentityReady>
  );
  const view = render(surface(true));
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Read my attachment' } });
  fireEvent.change(screen.getByLabelText('Choose attachments'), { target: { files: [file] } });
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
  const first = upload.mock.calls[0]![1];

  view.rerender(surface(false));
  expect(first.signal.aborted).toBe(true);
  const retry = await screen.findByRole('button', { name: /^Retry$/ });
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();

  view.rerender(surface(true));
  expect(upload).toHaveBeenCalledTimes(1);
  fireEvent.click(retry);
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));
  expect(upload.mock.calls[1]![1].idempotencyKey).toBe(first.idempotencyKey);
  await act(async () => receiveLateReceipt({ ...recovered, id: 'att_late' }));
  const sendButton = screen.getByRole('button', { name: 'Send message' });
  await waitFor(() => expect(sendButton).toBeEnabled());
  fireEvent.click(sendButton);
  expect(send).toHaveBeenCalledWith(expect.stringContaining(recovered.path), aPress);
});

it('drains the queued file after both occupied upload slots are interrupted', async () => {
  const files = ['first', 'second', 'third'].map((name) => new File([name], name + '.txt'));
  const lateReceipts: (() => void)[] = [];
  const receipt = (file: File): UploadedAttachment => ({
    id: file.name,
    agentId: 'agt_fixture',
    name: file.name,
    path: `/home/attachments/agt_fixture/${file.name}`,
    size: file.size,
    mediaType: file.type,
    sha256: 'a'.repeat(64),
  });
  const pending = (file: File) =>
    new Promise<UploadedAttachment>((resolve) => {
      lateReceipts.push(() => resolve(receipt(file)));
    });
  const upload = vi
    .fn<UploadAttachment>(async (file) => receipt(file))
    .mockImplementationOnce(pending)
    .mockImplementationOnce(pending);
  const surface = (ready: boolean) => (
    <QueryIdentityReady value={ready}>
      <Composer
        status="ready"
        running={false}
        busy={false}
        inputAvailability={{ allowed: true }}
        onSend={vi.fn()}
        onStop={vi.fn()}
        uploadAttachment={upload}
      />
    </QueryIdentityReady>
  );
  const view = render(surface(true));
  fireEvent.drop(screen.getByRole('textbox'), { dataTransfer: { files } });
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));

  view.rerender(surface(false));
  const attachments = within(screen.getByRole('list', { name: 'Attachments' }));
  expect(await attachments.findAllByRole('button', { name: 'Retry' })).toHaveLength(2);
  expect(attachments.getByText('Queued')).toBeVisible();
  expect(upload).toHaveBeenCalledTimes(2);
  expect(upload.mock.calls.slice(0, 2).every(([, options]) => options.signal.aborted)).toBe(true);

  view.rerender(surface(true));
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(3));
  expect(upload.mock.calls[2]![0]).toBe(files[2]);
  await act(async () => lateReceipts.forEach((resolve) => resolve()));
  const retries = attachments.getAllByRole('button', { name: 'Retry' });
  expect(retries).toHaveLength(2);

  for (const retry of retries) fireEvent.click(retry);
  await waitFor(() => expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled());
  expect(upload).toHaveBeenCalledTimes(5);
  for (const [originalIndex, retryIndex] of [
    [0, 3],
    [1, 4],
  ] as const) {
    const [file, options] = upload.mock.calls[originalIndex]!;
    const [retriedFile, retriedOptions] = upload.mock.calls[retryIndex]!;
    expect(retriedFile).toBe(file);
    expect(retriedOptions.idempotencyKey).toBe(options.idempotencyKey);
  }
});
