import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { newChannelDraft, object, type Fields } from '../channelForm/model';
import { readNewChannelDraft, writeNewChannelDraft } from '../channelForm/newChannelDraft';
import { ReplyFields } from './ReplyFields';
import { useState } from 'react';

it('review #6230: retains a blank invalid acknowledgement through the production draft codec', () => {
  const owner = 'fixture-blank-ack';
  const fields = { ...newChannelDraft(owner), name: 'Blank ack fixture' };
  const observe = vi.fn();
  function Editor({ initial }: { initial: Fields }) {
    const [value, setValue] = useState(initial);
    return (
      <ReplyFields
        value={value}
        onChange={(next) => {
          observe(next);
          setValue(next);
        }}
      />
    );
  }
  const first = render(<Editor initial={fields} />);
  const input = screen.getByLabelText('Acknowledgement delay (ms)') as HTMLInputElement;
  fireEvent.change(input, { target: { value: '' } });
  expect(input.value).toBe('');
  expect(input.validity.valid).toBe(false);
  const draft = observe.mock.lastCall?.[0] as Fields;
  expect(Number.isNaN(object(draft.reply).ack_after_ms)).toBe(true);
  writeNewChannelDraft(owner, draft, false);
  first.unmount();
  const restored = readNewChannelDraft(owner)!;
  expect(restored.fields.name).toBe('Blank ack fixture');
  render(<Editor initial={restored.fields} />);
  const recovered = screen.getByLabelText('Acknowledgement delay (ms)') as HTMLInputElement;
  expect(recovered.value).toBe('');
  expect(recovered.validity.valid).toBe(false);
});
