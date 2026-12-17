import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { client, page } from './DocumentPage.testFixture';

it('returns focus to Comments and keeps an unsent draft across both close paths', async () => {
  const comment = vi.fn();
  const api = client({ comment });
  page(api);
  const user = userEvent.setup();
  const opener = await screen.findByRole('button', { name: 'Comments' });
  const panel = () => screen.getByRole('region', { name: 'Document comments' });
  const close = () => within(panel()).getByRole('button', { name: 'Close comments' });
  const composer = () => within(panel()).getByRole('textbox', { name: 'Add a comment' });

  expect(api.comments).not.toHaveBeenCalled();
  await user.click(opener);
  close().focus();
  await user.keyboard('{Enter}');
  expect(opener).toHaveFocus();
  expect(opener).toHaveAttribute('aria-expanded', 'false');
  await user.keyboard('{Tab}');
  expect(screen.getByRole('button', { name: 'Share' })).toHaveFocus();

  for (const draft of ['First draft', 'Second draft']) {
    await user.click(opener);
    await user.clear(composer());
    await user.type(composer(), draft);
    const target = draft === 'First draft' ? close() : opener;
    target.focus();
    await user.keyboard('{Enter}');
    expect(opener).toHaveFocus();
    expect(opener).toHaveAttribute('aria-expanded', 'false');
    await user.keyboard('{Enter}');
    expect(composer()).toHaveValue(draft);
    await user.click(opener);
  }
  await waitFor(() => expect(api.comments).toHaveBeenCalledTimes(5));
  expect(comment).not.toHaveBeenCalled();
});
