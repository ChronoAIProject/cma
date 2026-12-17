import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { RepositoryDialog } from './RepositoryDialog';

it('keeps the default-branch guidance in the focused ref’s description', async () => {
  const actor = userEvent.setup();
  const save = vi.fn();
  render(<RepositoryDialog url="owner/project" reference="" onSave={save} onClose={vi.fn()} />);

  const ref = screen.getByRole('textbox', { name: 'Repository ref' });
  const add = screen.getByRole('button', { name: 'Add repo' });
  const guidance = /Leave blank to use the repository’s default branch/;
  await actor.tab();
  expect(ref).toHaveFocus();
  expect(ref).toHaveValue('');
  expect(ref).toHaveAccessibleDescription(guidance);
  expect(add).toBeEnabled();

  await actor.type(ref, 'feature/example');
  expect(ref).toHaveFocus();
  expect(ref).toHaveAccessibleDescription(guidance);
  expect(add).toBeEnabled();

  await actor.clear(ref);
  await actor.type(ref, 'invalid ref');
  expect(ref).toHaveAccessibleDescription(/Enter a valid repository ref.*Leave blank/);
  expect(ref).toHaveFocus();
  expect(add).toBeDisabled();
  await actor.keyboard('{Enter}');
  expect(save).not.toHaveBeenCalled();
  expect(ref).toHaveFocus();

  await actor.clear(ref);
  expect(ref).toHaveAccessibleDescription(guidance);
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  await actor.keyboard('{Enter}');
  expect(save).toHaveBeenCalledWith('https://github.com/owner/project', '');
});
