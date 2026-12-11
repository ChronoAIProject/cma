import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Checkbox } from './Checkbox';

it('reports native changes and follows the controlled mixed state', async () => {
  const actor = userEvent.setup();
  const onChange = vi.fn();
  const { rerender } = render(
    <Checkbox
      label="All items"
      description="Include archived items"
      checked={false}
      indeterminate
      onChange={onChange}
    />,
  );
  const checkbox = screen.getByRole('checkbox', { name: 'All items' });
  expect(checkbox).toHaveAccessibleDescription('Include archived items');
  expect(checkbox).toBePartiallyChecked();
  await actor.click(screen.getByText('All items'));
  expect(onChange).toHaveBeenCalledWith(true);
  rerender(<Checkbox label="All items" checked disabled onChange={onChange} />);
  expect(checkbox).toBeChecked();
  expect(checkbox).not.toBePartiallyChecked();
  await actor.click(checkbox);
  expect(onChange).toHaveBeenCalledTimes(1);
});
