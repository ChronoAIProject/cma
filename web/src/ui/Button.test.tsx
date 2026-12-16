import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Button } from './Button';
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
