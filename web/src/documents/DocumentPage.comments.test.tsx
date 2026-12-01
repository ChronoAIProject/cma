import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { DocumentError } from '../api/documents';
import { DocumentPage } from './DocumentPage';
import { client, id, page, view } from './DocumentPage.testFixture';

const commentsButton = () => screen.getByRole('button', { name: 'Comments' });
const comments = () => screen.getByRole('region', { name: 'Document comments' });
const composer = () => within(comments()).getByRole('textbox', { name: 'Add a comment' });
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
  expect(screen.queryByRole('region', { name: 'Document comments' })).toBeNull();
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

it('keeps the posting failure and original retry through a successful thread refresh', async () => {
  const user = userEvent.setup();
  const draft = 'Please check this version.';
  const posted = {
    id: 'comment_1',
    author_subject: 'owner',
    body: draft,
    document_revision: view.source_revision,
    created_at: view.created_at,
  };
  const comment = vi
    .fn()
    .mockRejectedValueOnce(new DocumentError('Comment service unavailable.', 503))
    .mockResolvedValueOnce({ document: { ...view, revision: view.revision + 1 }, comment: posted });
  const load = vi
    .fn()
    .mockResolvedValueOnce({ items: [], next: null })
    .mockRejectedValueOnce(new DocumentError('Thread could not be loaded.', 503))
    .mockResolvedValueOnce({ items: [], next: null })
    .mockResolvedValueOnce({ items: [posted], next: null });
  page(client({ comment, comments: load }));
  await user.click(await screen.findByRole('button', { name: 'Comments' }));
  await within(comments()).findByText('No comments yet.');
  await user.type(composer(), draft);
  await user.click(within(comments()).getByRole('button', { name: /^Comment$/ }));
  await within(comments()).findByText('Comment service unavailable.');
  await user.click(within(comments()).getByRole('button', { name: 'Close comments' }));
  await user.keyboard('{Enter}');
  await within(comments()).findByText('Thread could not be loaded.');
  await user.click(within(comments()).getByRole('button', { name: 'Retry loading' }));
  await waitFor(() =>
    expect(within(comments()).queryByText('Thread could not be loaded.')).toBeNull(),
  );
  const retry = within(comments()).getByRole('button', { name: 'Retry comment' });
  expect(within(retry.closest('form')!).getByRole('alert')).toHaveTextContent(
    'Comment service unavailable.',
  );
  expect(composer()).toHaveValue(draft);
  expect(composer()).toBeDisabled();
  await user.click(retry);
  expect(comment).toHaveBeenCalledTimes(2);
  const [first, second] = comment.mock.calls;
  expect(first?.[2].idempotencyKey).toEqual(expect.any(String));
  expect(second?.[2].idempotencyKey).toBe(first?.[2].idempotencyKey);
  expect(second?.slice(0, 2)).toEqual([
    id,
    { body: draft, document_revision: view.source_revision },
  ]);
  await within(comments()).findByText(draft);
  expect(composer()).toHaveValue('');
  expect(composer()).toBeEnabled();
  expect(within(comments()).queryByRole('alert')).toBeNull();
});
