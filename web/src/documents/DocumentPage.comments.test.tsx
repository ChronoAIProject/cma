import { act, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { DocumentError, type DocumentMutation, type DocumentsClient } from '../api/documents';
import { DocumentPage } from './DocumentPage';
import { client, id, page, view } from './DocumentPage.testFixture';

const commentsButton = () => screen.getByRole('button', { name: 'Comments' });
const comments = () => screen.getByRole('complementary', { name: 'Document comments' });
const composer = () => within(comments()).getByRole('textbox', { name: 'Add a comment' });
const submit = (name = 'Comment') => within(comments()).getByRole('button', { name });
const receipt: DocumentMutation = { document: { ...view, revision: 4 } };

it('keeps unsent comments across sidebar closes and isolates them to the document and viewer', async () => {
  const user = userEvent.setup();
  const otherId = `doc_${'b'.repeat(32)}`;
  const api = client({
    read: vi.fn((id: string) => Promise.resolve({ ...view, id })),
    comment: vi.fn(),
  });
  const onNavigate = vi.fn();
  const renderPage = (documentId: string, viewer: string) => (
    <DocumentPage client={api} id={documentId} viewer={viewer} onNavigate={onNavigate} />
  );
  const { rerender } = render(renderPage(id, 'owner'));
  await screen.findByRole('textbox', { name: 'Document content' });
  expect(api.comments).not.toHaveBeenCalled();
  await user.click(commentsButton());
  await user.type(composer(), 'Unsent comment');
  await user.click(within(comments()).getByRole('button', { name: 'Close comments' }));
  expect(commentsButton()).toHaveFocus();
  expect(screen.queryByRole('complementary', { name: 'Document comments' })).toBeNull();
  await user.keyboard('{Enter}');
  expect(composer()).toHaveValue('Unsent comment');
  expect(api.comment).not.toHaveBeenCalled();

  rerender(renderPage(otherId, 'owner'));
  await user.click(await screen.findByRole('button', { name: 'Comments' }));
  expect(composer()).toHaveValue('');
  await user.type(composer(), 'Different document');

  rerender(renderPage(otherId, 'another-viewer'));
  await user.click(await screen.findByRole('button', { name: 'Comments' }));
  expect(composer()).toHaveValue('');
});

it.each(['keyboard', 'pointer'])(
  'keeps focus during a %s post and returns it to the composer',
  async (method) => {
    const user = userEvent.setup();
    let acknowledge!: (value: DocumentMutation) => void;
    const comment = vi.fn(
      () =>
        new Promise<DocumentMutation>((resolve) => {
          acknowledge = resolve;
        }),
    );
    page(client({ comment }));
    await user.click(await screen.findByRole('button', { name: 'Comments' }));
    await user.type(composer(), 'A comment');
    if (method === 'keyboard') {
      await user.tab();
      expect(submit()).toHaveFocus();
      await user.keyboard('{Enter}');
    } else {
      await user.click(submit());
    }
    expect(submit('Posting…')).toHaveFocus();
    expect(submit('Posting…')).toHaveAttribute('aria-disabled', 'true');
    await user.keyboard('{Enter}');
    expect(comment).toHaveBeenCalledTimes(1);
    await act(async () => acknowledge(receipt));
    expect(composer()).toHaveFocus();
    expect(composer()).toHaveValue('');
    expect(submit()).toHaveAttribute('aria-disabled', 'true');
  },
);

it('keeps an uncertain post and its idempotency key across a close without stealing focus', async () => {
  const user = userEvent.setup();
  let acknowledge!: (value: DocumentMutation) => void;
  const comment = vi
    .fn<DocumentsClient['comment']>()
    .mockRejectedValueOnce(new DocumentError('Try the same comment again.', 503))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          acknowledge = resolve;
        }),
    );
  page(client({ comment }));
  await user.click(await screen.findByRole('button', { name: 'Comments' }));
  await user.type(composer(), 'A retryable comment');
  await user.click(submit());
  expect(await within(comments()).findByRole('alert')).toHaveTextContent(
    'Try the same comment again.',
  );
  expect(submit('Retry comment')).toHaveFocus();
  await user.click(within(comments()).getByRole('button', { name: 'Close comments' }));
  await user.click(commentsButton());
  expect(composer()).toHaveValue('A retryable comment');
  expect(composer()).toHaveAttribute('readonly');
  await user.click(submit('Retry comment'));
  const first = comment.mock.calls[0]!;
  const retry = comment.mock.calls[1]!;
  expect(retry[1]).toEqual(first[1]);
  expect(retry[2].idempotencyKey).toBe(first[2].idempotencyKey);

  await user.click(within(comments()).getByRole('button', { name: 'Close comments' }));
  await act(async () => acknowledge(receipt));
  expect(commentsButton()).toHaveFocus();
  await user.click(commentsButton());
  expect(composer()).toHaveValue('');
});
