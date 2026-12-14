import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { expect, it, vi } from 'vitest';
import { useStudioForm } from '../studio/session';
import { newChannelDraft, object } from './model';
import { ProfileEnvironment } from '../studio/ProfileEnvironment';

function setup(initial: unknown) {
  const changed = vi.fn();
  function Editor() {
    const [value, setValue] = useState(initial);
    return (
      <ProfileEnvironment
        label="Environment values"
        value={value}
        onChange={(next) => {
          setValue(next);
          changed(next);
        }}
      />
    );
  }
  render(<Editor />);
  return changed;
}

const group = (name: string) => screen.getByRole('group', { name });
const field = (name: string) => screen.getByRole('textbox', { name });
const enter = (name: string, value: string) => fireEvent.change(field(name), { target: { value } });

function chooseType(label: string, type: string) {
  fireEvent.click(screen.getByRole('button', { name: `${label} value type` }));
  fireEvent.click(screen.getByRole('option', { name: type }));
}

function removeFirstObject() {
  const row = group('qa_items 1').parentElement!;
  fireEvent.click(within(row).getByRole('button', { name: /^Remove qa_items \d+$/ }));
}

it('numbers Remove buttons like their inputs and removes the named first item', () => {
  const changed = setup({ qa_items: ['A', 'B'] });
  expect(field('qa_items 1')).toHaveValue('A');
  expect(field('qa_items 2')).toHaveValue('B');
  expect(screen.getByRole('button', { name: 'Remove qa_items 1' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Remove qa_items 2' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Remove qa_items 0' })).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole('button', { name: 'Remove qa_items 1' }));
  expect(field('qa_items 1')).toHaveValue('B');
  expect(screen.queryByRole('textbox', { name: 'qa_items 2' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Remove qa_items 1' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Remove qa_items 2' })).not.toBeInTheDocument();
  expect(changed).toHaveBeenLastCalledWith({ qa_items: ['B'] });
});

it.each([
  { item: 'first', items: ['A', 'B'] },
  { item: 'last', items: ['A'] },
])('keeps focus in the list when removing the $item item with the keyboard', async ({ items }) => {
  const user = userEvent.setup();
  const changed = setup({ qa_items: items });
  const list = group('qa_items');
  await user.tab();
  await user.tab();
  expect(within(list).getByRole('button', { name: 'Remove qa_items 1' })).toHaveFocus();

  await user.keyboard('{Enter}');

  expect(changed).toHaveBeenLastCalledWith({ qa_items: items.slice(1) });
  expect(document.body).not.toHaveFocus();
  expect(list.contains(document.activeElement)).toBe(true);
  if (items.length > 1) {
    expect(field('qa_items 1')).toHaveValue('B');
    expect(field('qa_items 1')).toHaveFocus();
  } else {
    expect(within(list).getByRole('button', { name: 'Add item' })).toHaveFocus();
  }
});

it('keeps the second object’s pending field name and adds wanted after removing the first', () => {
  const changed = setup({});
  enter('Environment values field name', 'qa_items');
  chooseType('Environment values', 'list');
  fireEvent.click(screen.getByRole('button', { name: 'Add field' }));
  chooseType('qa_items', 'object');
  fireEvent.click(screen.getByRole('button', { name: 'Add item' }));
  fireEvent.click(screen.getByRole('button', { name: 'Add item' }));
  enter('qa_items 2 field name', 'keep_second');
  fireEvent.click(within(group('qa_items 2')).getByRole('button', { name: 'Add field' }));
  enter('qa_items 1 field name', 'discarded');
  enter('qa_items 2 field name', 'wanted');
  const survivingInput = field('qa_items 2 field name');

  removeFirstObject();
  expect(field('keep_second')).toHaveValue('');
  expect(field('qa_items 1 field name')).toHaveValue('wanted');
  expect(field('qa_items 1 field name')).toBe(survivingInput);
  expect(screen.queryByDisplayValue('discarded')).not.toBeInTheDocument();
  fireEvent.click(within(group('qa_items 1')).getByRole('button', { name: 'Add field' }));
  expect(field('wanted')).toHaveValue('');
  expect(changed).toHaveBeenLastCalledWith({ qa_items: [{ keep_second: '', wanted: '' }] });
});

it('preserves the surviving object’s pending field through a channel form edit', () => {
  const initial = newChannelDraft('fixture-owner');
  const restored = {
    fields: {
      ...initial,
      profile: {
        ...object(initial.profile),
        environment: { qa_items: [{}, { keep_second: 'marker' }] },
      },
    },
    open: true,
    privateFields: false,
  };
  function Editor() {
    const { draft, edit } = useStudioForm(undefined, 'fixture-owner', restored);
    const profile = object(draft.profile);
    return (
      <ProfileEnvironment
        label="Environment values"
        value={profile.environment}
        onChange={(environment) =>
          edit('draft', { ...draft, profile: { ...profile, environment } })
        }
      />
    );
  }
  render(<Editor />);
  enter('qa_items 1 field name', 'discarded');
  enter('qa_items 2 field name', 'wanted');
  expect(field('qa_items 2 field name')).toHaveValue('wanted');

  removeFirstObject();

  expect(field('keep_second')).toHaveValue('marker');
  const pending = field('qa_items 1 field name');
  expect(pending).toHaveValue('wanted');
  expect(screen.queryByDisplayValue('discarded')).not.toBeInTheDocument();
  fireEvent.click(within(group('qa_items 1')).getByRole('button', { name: 'Add field' }));
  expect(field('wanted')).toBeVisible();
  expect(pending).toHaveValue('');
});

it.each(['object', 'list'] as const)(
  'preserves drafts in nested %s values when an outer list item is removed',
  (type) => {
    const nested = (value: unknown) => (type === 'object' ? value : [value]);
    const changed = setup({
      qa_items: [{ nested: nested({}) }, { nested: nested({ keep_second: 'kept' }) }],
    });
    const label = type === 'object' ? 'nested' : 'nested 1';
    const first = within(group('qa_items 1')).getByRole('textbox', {
      name: `${label} field name`,
    });
    const second = within(group('qa_items 2')).getByRole('textbox', {
      name: `${label} field name`,
    });
    fireEvent.change(first, { target: { value: 'discarded' } });
    fireEvent.change(second, { target: { value: 'wanted' } });
    const secondNested = within(group('qa_items 2')).getByRole('group', { name: label });
    fireEvent.click(within(secondNested).getByRole('button', { name: `${label} value type` }));
    fireEvent.click(screen.getByRole('option', { name: 'boolean' }));

    removeFirstObject();
    expect(field('keep_second')).toHaveValue('kept');
    expect(field(`${label} field name`)).toHaveValue('wanted');
    expect(field(`${label} field name`)).toBe(second);
    expect(screen.queryByDisplayValue('discarded')).not.toBeInTheDocument();
    fireEvent.click(within(group(label)).getByRole('button', { name: 'Add field' }));
    expect(screen.getByRole('checkbox', { name: 'wanted' })).not.toBeChecked();
    expect(changed).toHaveBeenLastCalledWith({
      qa_items: [{ nested: nested({ keep_second: 'kept', wanted: false }) }],
    });
  },
);

it('preserves object drafts when removing within a nested list and uses one-based nested names', () => {
  const changed = setup({ qa_items: [[{}, { keep_second: 'kept' }]] });
  enter('qa_items 1 1 field name', 'discarded');
  enter('qa_items 1 2 field name', 'wanted');
  const row = group('qa_items 1 1').parentElement!;
  fireEvent.click(within(row).getByRole('button', { name: /^Remove qa_items 1 \d+$/ }));
  expect(field('qa_items 1 1 field name')).toHaveValue('wanted');
  expect(field('keep_second')).toHaveValue('kept');
  expect(screen.getByRole('button', { name: 'Remove qa_items 1 1' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Remove qa_items 1 0' })).not.toBeInTheDocument();
  fireEvent.click(within(group('qa_items 1 1')).getByRole('button', { name: 'Add field' }));
  expect(changed).toHaveBeenLastCalledWith({ qa_items: [[{ keep_second: 'kept', wanted: '' }]] });
});
