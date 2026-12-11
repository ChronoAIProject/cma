import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Switch } from './Switch';

it('toggles with the keyboard and gives a disabled control no action', async () => {
  const actor = userEvent.setup();
  const onChange = vi.fn();
  const { rerender } = render(<Switch label="Updates" checked={false} onChange={onChange} />);
  const toggle = screen.getByRole('switch', { name: 'Updates' });
  await actor.tab();
  expect(toggle).toHaveFocus();
  await actor.keyboard(' ');
  expect(onChange).toHaveBeenCalledWith(true);
  rerender(<Switch label="Updates" checked disabled onChange={onChange} />);
  expect(toggle).toBeChecked();
  await actor.click(toggle);
  expect(onChange).toHaveBeenCalledTimes(1);
});
