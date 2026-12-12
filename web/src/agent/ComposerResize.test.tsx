import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Composer } from './Composer';

it('keeps the same editor and lets CSS bound long drafts without measuring each keystroke', async () => {
  const user = userEvent.setup();
  const onSend = vi.fn();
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
  const measure = vi.fn(() => 3600);
  Object.defineProperty(field, 'scrollHeight', { configurable: true, get: measure });
  const content = Array.from({ length: 120 }, (_, index) => String(index)).join('\n');
  fireEvent.change(field, { target: { value: content } });
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(field);
  expect(field).toHaveValue(content);
  expect(field.style.height).toBe('');
  expect(measure).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  expect(onSend).toHaveBeenCalledWith(content, expect.any(Function));
});
