import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { FormField } from './FormField';
import { fieldState } from './fieldBinding';

it('uses one instruction when the current error repeats the hint', () => {
  const instruction = 'Enter a whole number from 0 to 60,000.';
  const field = (revision: number, error?: string) => (
    <FormField
      label="Delay"
      hint={instruction}
      revision={revision}
      state={fieldState(revision, error)}
    >
      {(binding) => <input {...binding} value={revision} readOnly />}
    </FormField>
  );
  const { rerender } = render(field(60_001, instruction));
  const input = screen.getByRole('textbox', { name: 'Delay' });
  expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(input).toHaveAccessibleDescription(instruction);
  expect(screen.getAllByText(instruction)).toHaveLength(1);

  rerender(field(1500));
  expect(input).not.toHaveAttribute('aria-invalid');
  expect(input).toHaveAccessibleDescription(instruction);
  expect(screen.getAllByText(instruction)).toHaveLength(1);
});

it('clears a rejected revision from the visible error, description and native validity', () => {
  const error = 'This name is already in use.';
  const rejection = fieldState(1, error);
  const field = (revision: number) => (
    <FormField label="Name" hint="Choose a name." revision={revision} state={rejection}>
      {(binding) => <input {...binding} defaultValue="Example" />}
    </FormField>
  );
  const { rerender } = render(field(1));
  const control = screen.getByRole<HTMLInputElement>('textbox', { name: 'Name' });
  const id = control.id;
  expect(control).toHaveAccessibleDescription(`Choose a name. ${error}`);
  expect(control.validationMessage).toBe(error);
  expect(control.validity.customError).toBe(true);

  rerender(field(2));
  expect(control.id).toBe(id);
  expect(control).not.toHaveAttribute('aria-invalid');
  expect(control).toHaveAccessibleDescription('Choose a name.');
  expect(control.validity.valid).toBe(true);
  expect(screen.queryByText(error)).not.toBeInTheDocument();
});

it('reports untouched native constraints after a submit attempt and after constraint changes', () => {
  const field = (min: number) => (
    <form>
      <FormField label="Amount" revision={1} state={fieldState(1)}>
        {(binding) => <input {...binding} type="number" min={min} defaultValue="1" />}
      </FormField>
    </form>
  );
  const { rerender } = render(field(2));
  const control = screen.getByRole<HTMLInputElement>('spinbutton', { name: 'Amount' });
  expect(control).not.toHaveAttribute('aria-invalid');
  fireEvent.invalid(control);
  expect(control).toHaveAttribute('aria-invalid', 'true');
  expect(control).toHaveAccessibleDescription(control.validationMessage);
  expect(control.validity.rangeUnderflow).toBe(true);
  expect(control.validity.customError).toBe(false);

  rerender(field(0));
  expect(control.validity.valid).toBe(true);
  expect(control).not.toHaveAttribute('aria-invalid');
  expect(control).not.toHaveAttribute('aria-describedby');
});
