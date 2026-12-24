import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { useRef, useState } from 'react';
import { useRepositoryControls } from './RepositoryChip';
import { TaskComposer } from './TaskComposer';

const repo = 'https://github.com/owner/fixture';

function Composer({
  url = '',
  supported,
  onRemove = vi.fn(),
}: {
  readonly url?: string;
  readonly supported?: boolean;
  readonly onRemove?: () => void;
}) {
  const input = useRef<HTMLTextAreaElement>(null);
  const [selection, setSelection] = useState({ url, reference: '' });
  const { controls, notice } = useRepositoryControls({
    ...selection,
    visible: true,
    contextual: false,
    repositorySupported: supported,
    onChange: (url, reference) => setSelection({ url, reference }),
    onRemoveFocus: onRemove,
  });
  return (
    <TaskComposer
      input={input}
      text="Keep this draft"
      errorId="fixture-error"
      disabled={false}
      onChange={vi.fn()}
      repositoryNotice={notice}
      repositoryControls
    >
      {controls}
    </TaskComposer>
  );
}

it('keeps supported controls in the footer and announces the default ref', () => {
  const empty = render(<Composer supported />);
  expect(screen.getByRole('button', { name: 'Add git repo' })).toBeEnabled();
  empty.unmount();
  render(<Composer url={repo} supported />);
  const edit = screen.getByRole('button', { name: 'owner/fixture' });
  expect(edit).toHaveAccessibleDescription('default');
  expect(edit.closest('[data-repository-controls]')).toBeInTheDocument();
});

it('keeps the retained repository notice above the footer and removes only its context', async () => {
  const callback = vi.fn();
  render(<Composer url={repo} supported={false} onRemove={callback} />);
  const remove = screen.getByRole('button', { name: 'Remove repository' });
  expect(remove).toHaveAccessibleDescription(/owner\/fixture · default.*unavailable/);
  const footer = within(remove.closest<HTMLElement>('[data-repository-controls]')!);
  expect(footer.queryByText(/unavailable/)).not.toBeInTheDocument();
  expect(footer.queryByRole('button', { name: 'owner/fixture' })).not.toBeInTheDocument();
  await userEvent.click(remove);
  expect(await screen.findByRole('button', { name: 'Add git repo' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Add git repo' })).toHaveAccessibleDescription(
    'Repository tasks are unavailable on this service.',
  );
  expect(screen.getByRole('textbox', { name: 'Your task' })).toHaveValue('Keep this draft');
  await vi.waitFor(() => expect(callback).toHaveBeenCalledOnce());
});

it('associates the checking reason with the disabled empty control', () => {
  render(<Composer />);
  const add = screen.getByRole('button', { name: 'Add git repo' });
  expect(add).toBeDisabled();
  expect(add).toHaveAccessibleDescription('Checking repository support…');
});
