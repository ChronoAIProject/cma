import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { startTransition, useState } from 'react';
import { expect, it, vi } from 'vitest';
import { Operations } from '../ConsolePages';
import { ShellCommandMenu } from './ShellCommandMenu';

vi.mock('react', { spy: true });

it('navigates to the resolved Operations module without a transition', async () => {
  await Operations.load();
  const navigate = vi.fn();
  function Harness() {
    const [open, setOpen] = useState(true);
    return (
      <ShellCommandMenu
        open={open}
        onOpenChange={setOpen}
        enabled
        navigation={{ status: 'loading' }}
        onNavigate={navigate}
        onOpenEnvironments={vi.fn()}
        canOpenTriggers={false}
        canOpenOperations
      />
    );
  }
  render(<Harness />);
  const user = userEvent.setup();
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'Operations');
  vi.mocked(startTransition).mockClear();
  await user.keyboard('{Enter}');
  expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'operations' });
  expect(startTransition).not.toHaveBeenCalled();
});
