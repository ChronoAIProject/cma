import { fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { expect, it } from 'vitest';
import { NumberField } from './Fields';

it('describes an out-of-range value before submit and clears it on correction', () => {
  function Form() {
    const [value, setValue] = useState(7);
    return (
      <form>
        <NumberField label="Limit" value={value} onChange={setValue} hint="Per delivery." />
      </form>
    );
  }
  render(<Form />);
  const limit = screen.getByRole<HTMLInputElement>('spinbutton', { name: 'Limit' });
  fireEvent.input(limit, { target: { value: '-1' } });
  fireEvent.blur(limit);
  expect(limit.validity.rangeUnderflow).toBe(true);
  expect(limit).toHaveAttribute('aria-invalid', 'true');
  expect(limit).toHaveAccessibleDescription(`Per delivery. ${limit.validationMessage}`);

  fireEvent.input(limit, { target: { value: '5' } });
  expect(limit.validity.valid).toBe(true);
  expect(limit).not.toHaveAttribute('aria-invalid');
  expect(limit).toHaveAccessibleDescription('Per delivery.');
});
