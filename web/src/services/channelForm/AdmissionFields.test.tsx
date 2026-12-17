import { useState } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AdmissionFields } from '../studio/AdmissionFields';
import type { Fields } from './model';

function renderAdmission(initial: Fields) {
  const onChange = vi.fn();
  function Form() {
    const [value, setValue] = useState(initial);
    return (
      <AdmissionFields
        value={value}
        onChange={(next) => {
          setValue(next);
          onChange(next);
        }}
      />
    );
  }
  render(<Form />);
  return onChange;
}

function choose(policy: string, option: string) {
  fireEvent.click(screen.getByRole('button', { name: policy }));
  fireEvent.click(screen.getByRole('option', { name: option }));
}

const scopedLabel = 'Sender, chat and group rules';
const scoped = {
  type: 'scoped',
  senders: { type: 'allowlist', ids: ['sender-z', 'sender-a'] },
  chats: { type: 'allowlist', ids: ['chat-a'] },
  groups: 'deny',
};

it.each([
  { name: 'a single sender ID', ids: ['sender-a'] },
  {
    name: 'multiple sender IDs in their original order',
    ids: ['sender-z', 'sender-a', 'sender-m'],
  },
  { name: 'an empty sender list', ids: [] },
  { name: 'an empty sender entry', ids: [''] },
  {
    name: 'empty, duplicate and untrimmed entries',
    ids: ['', 'sender-z', ' sender-a ', 'sender-z', ''],
  },
])('preserves $name through an allowlist → scoped → allowlist round-trip', ({ ids }) => {
  const initial = { type: 'allowlist', sender_ids: ids };
  const onChange = renderAdmission(initial);

  choose('Admission policy', scopedLabel);
  expect(onChange).toHaveBeenLastCalledWith(
    expect.objectContaining({ type: 'scoped', senders: { type: 'allowlist', ids } }),
  );
  expect(
    screen
      .queryAllByRole('textbox', { name: /^Senders IDs / })
      .map((input) => (input as HTMLInputElement).value),
  ).toEqual(ids);

  choose('Admission policy', 'Allowed senders');
  expect(onChange).toHaveBeenLastCalledWith(initial);
  expect(
    screen
      .queryAllByRole('textbox', { name: /^Allowed sender IDs / })
      .map((input) => (input as HTMLInputElement).value),
  ).toEqual(ids);
});

it.each(['open', 'deny'])('starts an empty allowlist when scoped senders are %s', (type) => {
  const onChange = renderAdmission({ ...scoped, senders: { type } });

  choose('Admission policy', 'Allowed senders');

  expect(onChange).toHaveBeenLastCalledWith({ type: 'allowlist', sender_ids: [] });
  expect(screen.queryByRole('textbox', { name: /^Allowed sender IDs / })).not.toBeInTheDocument();
});

it('preserves edits made to sender IDs in scoped rules when switching back to allowed senders', () => {
  const onChange = renderAdmission({ type: 'allowlist', sender_ids: ['sender-original'] });
  choose('Admission policy', scopedLabel);
  fireEvent.change(screen.getByLabelText('Senders IDs 1'), {
    target: { value: 'sender-edited-z' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Add Senders IDs' }));
  fireEvent.click(screen.getByRole('button', { name: 'Add Senders IDs' }));
  fireEvent.change(screen.getByLabelText('Senders IDs 3'), {
    target: { value: 'sender-edited-a' },
  });

  choose('Admission policy', 'Allowed senders');

  expect(onChange).toHaveBeenLastCalledWith({
    type: 'allowlist',
    sender_ids: ['sender-edited-z', '', 'sender-edited-a'],
  });
  expect(screen.getByLabelText('Allowed sender IDs 1')).toHaveValue('sender-edited-z');
  expect(screen.getByLabelText('Allowed sender IDs 2')).toHaveValue('');
  expect(screen.getByLabelText('Allowed sender IDs 3')).toHaveValue('sender-edited-a');
});

it('preserves sender IDs through a scoped → allowlist → scoped round-trip', () => {
  const onChange = renderAdmission(scoped);

  choose('Admission policy', 'Allowed senders');
  choose('Admission policy', scopedLabel);

  expect(onChange).toHaveBeenLastCalledWith(
    expect.objectContaining({ type: 'scoped', senders: scoped.senders }),
  );
});

it('keeps sender IDs when reselecting the allowed senders policy', () => {
  renderAdmission({ type: 'allowlist', sender_ids: ['sender-a'] });

  choose('Admission policy', 'Allowed senders');

  expect(screen.getByLabelText('Allowed sender IDs 1')).toHaveValue('sender-a');
});

it('keeps identity IDs when reselecting scoped or identity policies', () => {
  renderAdmission(scoped);

  choose('Admission policy', scopedLabel);
  choose('Senders policy', 'allowlist');
  choose('Chats policy', 'allowlist');

  expect(screen.getByLabelText('Senders IDs 1')).toHaveValue('sender-z');
  expect(screen.getByLabelText('Senders IDs 2')).toHaveValue('sender-a');
  expect(screen.getByLabelText('Chats IDs 1')).toHaveValue('chat-a');
});
