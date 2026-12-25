import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { QueuedMessages, UnappliedQueuedEdits, type QueuedMessageItem } from './QueuedMessages';
import { attachmentMarker } from './attachments';

const text = `Revised instruction\n保留原文${attachmentMarker}${JSON.stringify([
  {
    name: 'notes.txt',
    path: '/home/attachments/notes.txt',
    media_type: 'text/plain',
    size_bytes: 8,
  },
])}`;
const waiting: QueuedMessageItem = {
  responseId: 'resp_one',
  commandId: 'cmd_one',
  revision: 7,
  input: 'Original queued message',
};
const pending: QueuedMessageItem = {
  ...waiting,
  needsRecovery: true,
  pendingEdit: text,
};

it.each([false, true])(
  'keeps a recovered edit readable when clipboard failure is %s',
  async (fails) => {
    const user = userEvent.setup();
    const copy = vi.spyOn(navigator.clipboard, 'writeText');
    if (fails) copy.mockRejectedValue(new Error('Denied'));
    else copy.mockResolvedValue();
    const edit = vi.fn(),
      remove = vi.fn(),
      recover = vi.fn().mockRejectedValue(new Error('Full'));
    const neighbor = {
      responseId: 'resp_two',
      commandId: 'cmd_two',
      revision: 3,
      input: 'Neighbor',
    };
    const draw = (item = pending) => (
      <QueuedMessages
        items={[item, neighbor]}
        onEdit={edit}
        onRemove={remove}
        onRecover={recover}
      />
    );
    const view = render(draw());
    const field = screen.getByRole('textbox', { name: 'Edit awaiting confirmation' });
    expect(field).toHaveValue(text);
    expect(field).toHaveAttribute('readonly');
    expect(screen.getByText('Original queued message')).toBeVisible();
    const row = within(screen.getByRole('article', { name: 'Queued message 1' }));
    expect(row.getByRole('button', { name: 'Edit queued message content' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    expect(row.queryByRole('button', { name: 'Remove queued message 1' })).toBeNull();
    await user.click(
      within(screen.getByRole('article', { name: 'Queued message 2' })).getByRole('button', {
        name: 'Edit queued message content',
      }),
    );
    fireEvent.change(screen.getByRole('textbox', { name: 'Queued message' }), {
      target: { value: 'Neighbor draft' },
    });
    await user.click(row.getByRole('button', { name: 'Copy edit' }));
    expect(copy).toHaveBeenCalledExactlyOnceWith(text);
    expect(await row.findByText(fails ? /Select and copy/ : 'Edit copied.')).toBeVisible();
    expect(field).toHaveValue(text);
    expect(edit).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
    expect(recover).not.toHaveBeenCalled();
    await user.click(row.getByRole('button', { name: 'Retry edit' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Nothing was sent again, because this browser can’t save it.',
    );
    expect(recover).toHaveBeenCalledExactlyOnceWith(pending);
    expect(field).toHaveValue(text);
    expect(screen.getByRole('textbox', { name: 'Queued message' })).toHaveValue('Neighbor draft');
    view.rerender(draw({ ...pending, needsRecovery: false, pendingEdit: undefined }));
    expect(screen.queryByRole('textbox', { name: 'Edit awaiting confirmation' })).toBeNull();
    copy.mockRestore();
  },
);

it('names why an edit was refused, and holds the next attempt until the named time', async () => {
  const user = userEvent.setup();
  const recover = vi.fn().mockResolvedValue(undefined);
  const dismiss = vi.fn();
  const refused: QueuedMessageItem = {
    ...pending,
    needsRecovery: false,
    refusedEdit: true,
    editBlocked: true,
    reason: 'Too many requests in a short time.',
    retryAt: Date.now() + 60_000,
  };
  const draw = (item: QueuedMessageItem) => (
    <QueuedMessages
      items={[item]}
      onEdit={vi.fn()}
      onRemove={vi.fn()}
      onRecover={recover}
      onDismissEdit={dismiss}
    />
  );
  const view = render(draw(refused));
  expect(screen.getByRole('textbox', { name: 'Unapplied edit' })).toHaveValue(text);
  const said = screen.getByRole('alert');
  expect(said).toBeVisible();
  expect(said).not.toHaveClass('sr-only');
  expect(said).toHaveTextContent(
    /^This edit was not applied\. Too many requests in a short time\. Try again after .+ UTC\.$/,
  );
  expect(screen.getByRole('button', { name: 'Copy edit' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Retry edit' })).toBeDisabled();
  view.rerender(draw({ ...refused, retryAt: undefined }));
  await user.click(screen.getByRole('button', { name: 'Retry edit' }));
  expect(recover).toHaveBeenCalledOnce();
  await user.click(screen.getByRole('button', { name: 'Dismiss draft' }));
  expect(dismiss).toHaveBeenCalledOnce();
});

it('says why a message was not removed, and holds "Remove" until the named time', () => {
  const said = 'This message was not removed. It may still be sent. Too many requests.';
  const draw = (retryAt?: number) => (
    <QueuedMessages
      items={[{ ...waiting, error: said, retryAt }]}
      onEdit={vi.fn()}
      onRemove={vi.fn()}
    />
  );
  const view = render(draw(Date.now() + 60_000));
  const remove = () => screen.getByRole('button', { name: 'Remove queued message 1' });
  expect(screen.getByRole('alert')).toHaveTextContent(`${said} Try again after`);
  expect(remove()).toBeDisabled();
  view.rerender(draw());
  expect(screen.getByRole('alert')).toHaveTextContent(said);
  expect(remove()).toBeEnabled();
});

it('shows a saved edit at a message that needs a review, with a way to ask again', async () => {
  const refresh = vi.fn().mockResolvedValue(undefined);
  const notice = { status: 'Needs review', canRefresh: true };
  render(
    <QueuedMessages
      items={[{ ...pending, notice, locked: true, canRepeat: true }]}
      onEdit={vi.fn()}
      onRemove={vi.fn()}
      onRecover={vi.fn()}
      onRefresh={refresh}
    />,
  );
  expect(screen.getByText('Needs review')).toBeVisible();
  expect(screen.queryByText('Queued ·')).toBeNull();
  expect(screen.getByRole('button', { name: 'Retry edit' })).toBeEnabled();
  await userEvent.click(screen.getByRole('button', { name: 'Refresh status' }));
  expect(refresh).toHaveBeenCalledOnce();
});

it('hides the editor while its edit is on its way, and closes it also if the edit never left', async () => {
  let end!: () => void;
  const save = vi.fn(() => new Promise<void>((resolve) => (end = resolve)));
  const draw = (change: Partial<QueuedMessageItem> = {}) => (
    <QueuedMessages items={[{ ...waiting, ...change }]} onEdit={save} onRemove={vi.fn()} />
  );
  const view = render(draw());
  await userEvent.click(screen.getByRole('button', { name: 'Edit queued message content' }));
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Better' } });
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  view.rerender(draw({ busy: true, pendingEdit: 'Better' }));
  expect(screen.getByRole('textbox', { name: 'Edit awaiting confirmation' })).toHaveValue('Better');
  expect(screen.queryByRole('textbox', { name: 'Queued message' })).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  const reason = 'The account could not be read.';
  view.rerender(draw({ refusedEdit: true, pendingEdit: 'Better', reason }));
  await act(async () => end());
  expect(screen.getByRole('textbox', { name: 'Unapplied edit' })).toHaveValue('Better');
  expect(screen.getByText(reason, { exact: false })).toBeVisible();
  view.rerender(draw());
  expect(screen.queryByRole('textbox')).toBeNull();
});

it('keeps an unapplied edit copyable without locking the current queue row', async () => {
  const user = userEvent.setup();
  const copy = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
  const onDismiss = vi.fn();
  const save = vi.fn().mockResolvedValue(undefined);
  const recover = vi.fn();
  render(
    <>
      <QueuedMessages
        items={[{ ...pending, revision: 8, input: 'Current message', needsRecovery: false }]}
        onEdit={save}
        onRemove={vi.fn()}
        onRecover={recover}
      />
      <UnappliedQueuedEdits drafts={[{ key: 'original-key', text }]} onDismiss={onDismiss} />
    </>,
  );
  const draft = within(screen.getByRole('region', { name: 'Unapplied queued edits' }));
  expect(draft.getByRole('textbox', { name: 'Unapplied edit' })).toHaveValue(text);
  expect(draft.getByText('The queued message changed', { exact: false })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry edit' })).toBeNull();
  await user.click(draft.getByRole('button', { name: 'Copy edit' }));
  expect(copy).toHaveBeenCalledExactlyOnceWith(text);
  await user.click(screen.getByRole('button', { name: 'Edit queued message content' }));
  expect(screen.getByRole('textbox', { name: 'Queued message' })).toHaveValue('Current message');
  await user.click(draft.getByRole('button', { name: 'Dismiss draft' }));
  expect(onDismiss).toHaveBeenCalledExactlyOnceWith('original-key');
  expect(save).not.toHaveBeenCalled();
  expect(recover).not.toHaveBeenCalled();
  copy.mockRestore();
});
