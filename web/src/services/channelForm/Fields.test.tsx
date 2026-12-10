import { fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { expect, it, vi } from 'vitest';
import { Choice, NumberField, Toggle } from '../studio/FieldControls';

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

it('binds a picker hint, field error and group error to the same menu button', () => {
  const onChange = vi.fn();
  const choice = (validationMessage?: string, groupErrorId?: string) => (
    <>
      <p id="targets-error">Choose fewer targets.</p>
      <Choice
        label="Target"
        value="default"
        options={['default']}
        hint="Where to send events."
        validationMessage={validationMessage}
        groupErrorId={groupErrorId}
        onChange={onChange}
      />
    </>
  );
  const { rerender } = render(choice('This target is unavailable.', 'targets-error'));
  const picker = screen.getByRole('button', { name: 'Target' });
  expect(picker).toHaveAccessibleDescription(
    'Where to send events. This target is unavailable. Choose fewer targets.',
  );
  expect(picker).toHaveAttribute('aria-invalid', 'true');
  rerender(choice(undefined, 'targets-error'));
  expect(picker).toHaveAccessibleDescription('Where to send events. Choose fewer targets.');
  expect(picker).toHaveAttribute('aria-invalid', 'true');
  rerender(choice());
  expect(picker).toHaveAccessibleDescription('Where to send events.');
  expect(picker).not.toHaveAttribute('aria-invalid');
  expect(onChange).not.toHaveBeenCalled();
});

it('binds a checkbox hint and associates group feedback without adding a native constraint', () => {
  const onChange = vi.fn();
  const toggle = (groupErrorId?: string) => (
    <>
      <p id="kinds-error">Remove unsupported kinds.</p>
      <Toggle
        label="Message"
        value={false}
        hint="Match messages."
        groupErrorId={groupErrorId}
        onChange={onChange}
      />
    </>
  );
  const { rerender } = render(toggle('kinds-error'));
  const checkbox = screen.getByRole<HTMLInputElement>('checkbox', { name: 'Message' });
  expect(checkbox).toHaveAccessibleDescription('Match messages. Remove unsupported kinds.');
  expect(checkbox).toHaveAttribute('aria-invalid', 'true');
  expect(checkbox.validity.valid).toBe(true);
  fireEvent.click(checkbox);
  expect(onChange).toHaveBeenCalledWith(true);
  rerender(toggle());
  expect(checkbox).not.toHaveAttribute('aria-invalid');
  expect(checkbox).toHaveAccessibleDescription('Match messages.');
});
