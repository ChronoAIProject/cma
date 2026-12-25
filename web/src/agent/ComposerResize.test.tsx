import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { Composer } from './Composer';
import type { MessagePress } from './ComposerProps';
import { aPress } from './messagePress.fixture';

afterEach(() => vi.restoreAllMocks());

it('measures the draft off-flow and clears the requested height when sending', async () => {
  const user = userEvent.setup();
  const onSend = vi.fn((_content: string, press: MessagePress) => press.saved());
  const measure = vi.spyOn(HTMLTextAreaElement.prototype, 'scrollHeight', 'get');
  render(
    <Composer
      status="ready"
      running={false}
      busy={false}
      inputAvailability={{ allowed: true }}
      onSend={onSend}
      onStop={vi.fn()}
    />,
  );
  const field = screen.getByRole('textbox', { name: 'Message' });
  measure.mockReturnValue(114);
  fireEvent.change(field, { target: { value: 'One\nTwo\nThree\nFour' } });
  expect(field.style.getPropertyValue('--composer-draft-height')).toBe('114px');
  measure.mockReturnValue(3600);
  const content = Array.from({ length: 120 }, (_, index) => String(index)).join('\n');
  fireEvent.change(field, { target: { value: content } });
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(field);
  expect(field).toHaveValue(content);
  expect(field.style.getPropertyValue('--composer-draft-height')).toBe('3600px');
  expect(measure.mock.contexts).not.toContain(field);
  field.scrollTop = 200;
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  expect(onSend).toHaveBeenCalledWith(content, aPress);
  expect(field).toHaveValue('');
  expect(field.style.getPropertyValue('--composer-draft-height')).toBe('');
  expect(field.scrollTop).toBe(0);
});
