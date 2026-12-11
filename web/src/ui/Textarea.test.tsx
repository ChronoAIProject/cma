import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Textarea } from './Textarea';

it('connects one label and both messages to the native control', async () => {
  const actor = userEvent.setup();
  const onChange = vi.fn();
  const { rerender } = render(
    <Textarea
      label="Notes"
      value=""
      description="Include a summary"
      error="A sentence is required"
      required
      onChange={onChange}
    />,
  );
  const field = screen.getByRole('textbox', { name: 'Notes' });
  expect(field).toHaveAccessibleDescription('Include a summary A sentence is required');
  expect(field).toBeInvalid();
  expect(field).toHaveAttribute('rows', '3');
  await actor.type(field, 'A');
  expect(onChange).toHaveBeenCalledWith('A');
  rerender(<Textarea label="Notes" value="Saved notes" readOnly rows={5} />);
  expect(field).toHaveValue('Saved notes');
  expect(field).toHaveAttribute('rows', '5');
  expect(field).not.toHaveAttribute('aria-invalid');
});
