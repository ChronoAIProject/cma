import { fireEvent, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { DocumentError } from '../api/documents';
import { client, id, page, view } from './DocumentPage.testFixture';

const receipt = { id, revision: 4, deleted_at: view.updated_at };

it('keeps the original confirmation and content through an unconfirmed deletion, then returns to the list', async () => {
  const remove = vi
    .fn()
    .mockRejectedValueOnce(new DocumentError('Unavailable', 503))
    .mockResolvedValue(receipt);
  const onNavigate = vi.fn();
  page(client({ delete: remove }), onNavigate);
  const content = await screen.findByRole('textbox', { name: 'Document content' });
  const trigger = screen.getByRole('button', { name: 'Delete document' });
  fireEvent.click(trigger);
  const dialog = screen.getByRole('dialog', { name: 'Delete document?' });
  expect(within(dialog).getByRole('heading', { name: 'Delete document?' })).toHaveFocus();
  expect(dialog).toHaveTextContent('Original');
  fireEvent.click(within(dialog).getByRole('button', { name: 'Delete document' }));
  expect(await within(dialog).findByRole('alert')).toHaveTextContent(
    'Deletion has not been confirmed',
  );
  expect(content).toHaveValue('# Original');
  expect(onNavigate).not.toHaveBeenCalled();
  fireEvent.click(within(dialog).getByRole('button', { name: 'Retry deletion' }));
  await vi.waitFor(() => expect(onNavigate).toHaveBeenCalledExactlyOnceWith({ kind: 'artifacts' }));
  expect(remove).toHaveBeenCalledTimes(2);
  expect(remove.mock.calls[0]?.slice(0, 2)).toEqual([id, 3]);
  expect(remove.mock.calls[1]?.slice(0, 2)).toEqual([id, 3]);
  expect(remove.mock.calls[1]?.[2].idempotencyKey).toBe(remove.mock.calls[0]?.[2].idempotencyKey);
});

it('keeps deletion unavailable to readers and while the owner has unsaved edits', async () => {
  const remove = vi.fn();
  const reader = page(
    client({ delete: remove, read: vi.fn().mockResolvedValue({ ...view, access: 'read' }) }),
  );
  await screen.findByRole('textbox', { name: 'Document content' });
  expect(screen.queryByRole('button', { name: 'Delete document' })).not.toBeInTheDocument();
  reader.unmount();
  page(client({ delete: remove }));
  fireEvent.change(await screen.findByRole('textbox', { name: 'Document content' }), {
    target: { value: '# Draft' },
  });
  expect(screen.getByRole('button', { name: 'Delete document' })).toBeDisabled();
  expect(remove).not.toHaveBeenCalled();
});

it('requires a fresh confirmation after a revision refusal', async () => {
  const remove = vi.fn().mockRejectedValue(new DocumentError('Conflict', 409));
  const api = client({ delete: remove });
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.click(screen.getByRole('button', { name: 'Delete document' }));
  const dialog = screen.getByRole('dialog', { name: 'Delete document?' });
  fireEvent.click(within(dialog).getByRole('button', { name: 'Delete document' }));
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('Reload the document');
  expect(within(dialog).queryByRole('button', { name: 'Retry deletion' })).not.toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole('button', { name: 'Reload latest' }));
  await vi.waitFor(() => expect(api.read).toHaveBeenCalledTimes(2));
  expect(remove).toHaveBeenCalledTimes(1);
});
