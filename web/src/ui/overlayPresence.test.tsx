import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Modal } from './Modal';
import { Picker } from './Picker';
import { PresenceExitingContext } from './Presence';
import { Tooltip } from './Tooltip';

const options = [
  { value: 'one', label: 'One' },
  { value: 'two', label: 'Two' },
];

it('withdraws Picker options during owner exit and waits for a fresh open', async () => {
  const user = userEvent.setup();
  const choose = vi.fn();
  const view = (exiting: boolean) => (
    <PresenceExitingContext value={exiting}>
      <div inert={exiting} aria-hidden={exiting || undefined}>
        <Picker label="Choice" value="one" options={options} onChange={choose} />
      </div>
    </PresenceExitingContext>
  );
  const { rerender } = render(view(false));
  const trigger = screen.getByRole('button', { name: 'Choice' });
  await user.click(trigger);
  const option = screen.getByRole('option', { name: 'Two' });
  rerender(view(true));
  const exposedWhileExiting = screen.queryByRole('listbox');
  await user.click(option);
  fireEvent.keyDown(option, { key: 'Enter' });
  fireEvent.keyUp(option, { key: 'Enter' });
  expect(choose).not.toHaveBeenCalled();
  expect(exposedWhileExiting).toBeNull();
  rerender(view(false));
  expect(trigger).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('listbox')).toBeNull();
  trigger.focus();
  await user.keyboard('{Enter}');
  await user.click(screen.getByRole('option', { name: 'Two' }));
  expect(choose).toHaveBeenCalledExactlyOnceWith('two');
});

it('withdraws the Tooltip when its owner exits and resets its toggle', async () => {
  const user = userEvent.setup();
  const press = vi.fn();
  const view = (exiting: boolean) => (
    <PresenceExitingContext value={exiting}>
      <div inert={exiting} aria-hidden={exiting || undefined}>
        <Tooltip
          trigger={<button onClick={press}>Help</button>}
          className="test-tooltip"
          pressToToggle
        >
          Details
        </Tooltip>
      </div>
    </PresenceExitingContext>
  );
  const { rerender } = render(view(false));
  const trigger = screen.getByRole('button', { name: 'Help' });
  await user.hover(trigger);
  expect(await screen.findByRole('tooltip')).toBeVisible();
  rerender(view(true));
  expect(screen.queryByRole('tooltip')).toBeNull();
  fireEvent.click(trigger);
  expect(press).not.toHaveBeenCalled();
  rerender(view(false));
  expect(trigger).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('tooltip')).toBeNull();
  fireEvent.click(trigger);
  expect(press).toHaveBeenCalledTimes(1);
  expect(await screen.findByRole('tooltip')).toBeVisible();
});

it('keeps keyboard selection inside a Modal with a nested Picker', async () => {
  const user = userEvent.setup();
  const choose = vi.fn();
  const close = vi.fn();
  render(
    <Modal open title="Settings" onClose={close}>
      <Picker label="Choice" value="one" options={options} onChange={choose} />
    </Modal>,
  );
  const dialog = screen.getByRole('dialog', { name: 'Settings' });
  const trigger = screen.getByRole('button', { name: 'Choice' });
  trigger.focus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('listbox')).toBeVisible();
  await user.keyboard('{End}{Enter}');
  expect(choose).toHaveBeenCalledExactlyOnceWith('two');
  expect(dialog).toBeVisible();
  expect(close).not.toHaveBeenCalled();
});
