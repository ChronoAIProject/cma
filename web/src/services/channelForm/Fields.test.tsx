import { useState } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { NumberField, StringList } from './Fields';

function Draft({ initial, max }: { initial: string[]; max?: number }) {
  const [rows, setRows] = useState(initial);
  return <StringList label="Route IDs" value={rows} onChange={setRows} max={max} />;
}

it.each([
  { name: 'first', initial: ['a', 'b', 'c'], row: 1, remaining: ['b', 'c'], focus: 1 },
  { name: 'middle', initial: ['a', 'b', 'c'], row: 2, remaining: ['a', 'c'], focus: 2 },
  { name: 'last', initial: ['a', 'b', 'c'], row: 3, remaining: ['a', 'b'], focus: 2 },
  { name: 'only', initial: ['a'], row: 1, remaining: [], focus: null },
])('moves focus after deleting the $name row', async ({ initial, row, remaining, focus }) => {
  const user = userEvent.setup();
  render(<Draft initial={initial} />);
  screen.getByRole('button', { name: `Remove Route IDs ${row}` }).focus();
  await user.keyboard('{Enter}');

  expect(screen.queryAllByRole<HTMLInputElement>('textbox').map((input) => input.value)).toEqual(
    remaining,
  );
  expect(
    focus === null
      ? screen.getByRole('button', { name: 'Add Route IDs' })
      : screen.getByRole('textbox', { name: `Route IDs ${focus}` }),
  ).toHaveFocus();
});

it('retains focus when Add reaches its limit and rejects another activation', async () => {
  const user = userEvent.setup();
  render(<Draft initial={[]} max={1} />);
  const add = screen.getByRole('button', { name: 'Add Route IDs' });
  add.focus();
  await user.keyboard('{Enter}');
  expect(add).toHaveFocus();
  expect(add).toHaveAttribute('aria-disabled', 'true');
  await user.keyboard('{Enter}');
  expect(screen.getAllByRole('textbox')).toHaveLength(1);
  expect(add).toHaveFocus();
});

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
