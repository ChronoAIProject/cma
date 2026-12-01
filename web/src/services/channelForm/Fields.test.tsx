import { useState } from 'react';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { StringList } from './Fields';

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
