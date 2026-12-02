import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { QueryIdentityReady } from '../data/queryIdentity';
import type { UploadAttachment, UploadedAttachment } from './attachments';
import { Composer } from './Composer';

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
  expect(send).toHaveBeenCalledWith(expect.stringContaining(recovered.path), expect.any(Function));
});
