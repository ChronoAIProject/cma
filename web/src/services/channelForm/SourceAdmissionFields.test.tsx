import { useState, type ComponentType } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ChannelPolicyFields } from './studio.test-support';
import { SetupPolicy } from './studio.test-support';
import { SourceAdmissionFields } from '../studio/AdmissionFields';
import type { Fields } from './model';

const admission = { type: 'allowlist', sender_ids: ['sender-z', '', 'sender-a'] };

function roundTrip(
  Editor: ComponentType<{ value: Fields; onChange: (next: Fields) => void }>,
  initial: Fields,
  label = 'Admission policy',
  scopedLabel = 'Sender, chat and group rules',
) {
  const onChange = vi.fn();
  function Form() {
    const [value, setValue] = useState(initial);
    return (
      <Editor
        value={value}
        onChange={(next) => {
          setValue(next);
          onChange(next);
        }}
      />
    );
  }
  render(<Form />);
  for (const option of [scopedLabel, 'Allowed senders']) {
    fireEvent.click(screen.getByRole('button', { name: label }));
    fireEvent.click(screen.getByRole('option', { name: option }));
  }
  expect(onChange).toHaveBeenLastCalledWith(initial);
  expect(screen.getByLabelText('Allowed sender IDs 1')).toHaveValue('sender-z');
  expect(screen.getByLabelText('Allowed sender IDs 2')).toHaveValue('');
  expect(screen.getByLabelText('Allowed sender IDs 3')).toHaveValue('sender-a');
}

it.each(['nyxid_relay', 'telegram', 'discord', 'native_lark', 'whatsapp'])(
  'preserves sender IDs and source fields when switching %s admission policies',
  (type) => {
    roundTrip(
      SourceAdmissionFields,
      { type, admission, future_setting: 'retained' },
      'Admission policy',
      type === 'whatsapp' ? 'Sender and chat rules' : 'Sender, chat and group rules',
    );
  },
);

it('preserves sender IDs when switching WhatsApp group admission policies', () => {
  roundTrip(SourceAdmissionFields, { type: 'whatsapp', admission, group_ids: ['group-a'] });
});

it('preserves sender IDs in producer setup policy', () => {
  roundTrip(SetupPolicy, { sources: [{ type: 'telegram', admission }] });
});

it.each([
  { name: 'setup', Editor: SetupPolicy },
  { name: 'channel settings', Editor: ChannelPolicyFields },
])('preserves sender IDs in connection admission through $name', ({ Editor }) => {
  roundTrip(
    Editor,
    { connection_ref: 'connection-fixture', connection_admission: admission, sources: [] },
    'Connection admission policy',
  );
});
