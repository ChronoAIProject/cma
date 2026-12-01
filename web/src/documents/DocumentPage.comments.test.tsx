import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { DocumentPage } from './DocumentPage';
import { client, id, view } from './DocumentPage.testFixture';

const commentsButton = () => screen.getByRole('button', { name: 'Comments' });
const comments = () => screen.getByRole('complementary', { name: 'Document comments' });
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
