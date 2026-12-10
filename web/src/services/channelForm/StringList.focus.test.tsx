import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { StringList } from '../studio/FieldControls';

it('preserves copied controlled rows and starts a new focus scope for a replacement draft', async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  const view = (value: readonly string[]) => (
    <StringList label="Route IDs" value={value} onChange={onChange} />
  );
  const field = (index: number) => screen.getByRole('textbox', { name: `Route IDs ${index}` });
  const remove = (index: number) =>
    screen.getByRole('button', { name: `Remove Route IDs ${index}` });
  const { rerender } = render(view(['same', 'middle', 'same']));
  const oldScope = screen.getByRole('group', { name: 'Route IDs' });
  const first = field(1);
  first.focus();
  rerender(view(['same', 'middle', 'same']));
  expect(first).toHaveFocus();
  expect(screen.getByRole('group', { name: 'Route IDs' })).toBe(oldScope);

  remove(2).focus();
  await user.keyboard('{Enter}');
  expect(onChange).toHaveBeenLastCalledWith(['same', 'same']);
  rerender(view(['same', 'replacement', 'same']));
  expect(oldScope).not.toBeInTheDocument();
  expect(field(1)).not.toBe(first);
  expect(document.body).toHaveFocus();

  remove(2).focus();
  await user.keyboard('{Enter}');
  rerender(view(['same', 'same']));
  expect(field(2)).toHaveFocus();
  await user.tab();
  expect(remove(2)).toHaveFocus();
});
