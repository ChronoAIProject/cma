import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Button, PressButton } from './Button';
import { IconLoadingOutline16 } from './icons';

it('preserves the shared button semantics and icon slot in the quiet variant', async () => {
  const onClick = vi.fn();
  const actor = userEvent.setup();
  const view = render(
    <Button
      variant="quiet"
      size="responsive"
      icon={<IconLoadingOutline16 />}
      aria-busy
      aria-disabled
    >
      New agent
    </Button>,
  );
  const button = screen.getByRole('button', { name: 'New agent' });
  expect(button).toHaveAttribute('type', 'button');
  expect(button).toHaveClass('button--quiet', 'button--responsive');
  expect(button).toHaveAttribute('aria-busy', 'true');
  expect(button).toHaveAttribute('aria-disabled', 'true');
  expect(button.querySelector('.button__icon')).toHaveAttribute('aria-hidden', 'true');
  button.focus();
  await actor.keyboard('{Enter}');
  expect(button).toHaveFocus();

  view.rerender(
    <Button variant="quiet" size="responsive" onClick={onClick}>
      New agent
    </Button>,
  );
  await actor.keyboard('{Enter}');
  expect(onClick).toHaveBeenCalledOnce();
});

it('refuses every press while it is held, and stays in reach', async () => {
  const actor = userEvent.setup();
  const onClick = vi.fn();
  const onSubmit = vi.fn((event: { preventDefault: () => void }) => event.preventDefault());
  const view = (held: boolean) => (
    <form onSubmit={onSubmit}>
      <input aria-label="Name" />
      <Button type="submit" held={held} onClick={onClick}>
        Save
      </Button>
    </form>
  );
  const { rerender } = render(view(false));
  const button = screen.getByRole('button', { name: 'Save' });
  act(() => button.focus());
  rerender(view(true));
  expect(button).toHaveFocus();
  await actor.keyboard('{Enter}');
  await actor.keyboard(' ');
  await actor.click(button);
  await actor.type(screen.getByRole('textbox'), 'Research{Enter}');
  expect(onClick).not.toHaveBeenCalled();
  expect(onSubmit).not.toHaveBeenCalled();

  // Somebody who comes to the button now has to hear that it is there, and unavailable.
  await actor.tab();
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute('aria-disabled', 'true');

  rerender(view(false));
  expect(button).toHaveFocus();
  expect(button).not.toHaveAttribute('aria-disabled');
  await actor.keyboard('{Enter}');
  expect(onClick).toHaveBeenCalledOnce();
  expect(onSubmit).toHaveBeenCalledOnce();
});

it('refuses the press events of React Aria as well', async () => {
  const actor = userEvent.setup();
  const onPress = vi.fn();
  const onSubmit = vi.fn((event: { preventDefault: () => void }) => event.preventDefault());
  const view = (held: boolean, isDisabled?: boolean) => (
    <form onSubmit={onSubmit}>
      <PressButton
        type="submit"
        held={held}
        isDisabled={isDisabled}
        onPressStart={onPress}
        onPress={onPress}
      >
        Save
      </PressButton>
    </form>
  );
  const { rerender } = render(view(false));
  const button = screen.getByRole('button', { name: 'Save' });
  act(() => button.focus());
  rerender(view(true));
  expect(button).toHaveFocus();
  expect(button).toBeEnabled();
  expect(button).toHaveAttribute('aria-disabled', 'true');
  await actor.keyboard('{Enter}');
  await actor.keyboard(' ');
  await actor.click(button);
  expect(onPress).not.toHaveBeenCalled();
  expect(onSubmit).not.toHaveBeenCalled();

  rerender(view(false));
  expect(button).toHaveFocus();
  await actor.click(button);
  expect(onPress).toHaveBeenCalledTimes(2);
  expect(onSubmit).toHaveBeenCalledOnce();

  rerender(view(true, true));
  expect(button).toBeDisabled();
});
