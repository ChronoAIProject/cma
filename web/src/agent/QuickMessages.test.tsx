import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Composer } from './Composer';
import type { MessagePress } from './ComposerProps';
import { QuickMessages } from './QuickMessages';
import { useState, type ComponentProps } from 'react';
import { aPress } from './messagePress.fixture';

const messages = [
  {
    name: 'Introduce Truretruing',
    description: 'Introduce the project and what you can do with it.',
    text: 'Read the project introduction and explain its purpose.',
  },
] as const;
const defaults: ComponentProps<typeof Composer> = {
  status: 'ready',
  busy: false,
  running: false,
  inputAvailability: { allowed: true },
  onSend: vi.fn(),
  onStop: vi.fn(),
  quickMessages: messages,
};

it('sends the exact shortcut once through normal admission while preserving a typed draft', async () => {
  const actor = userEvent.setup();
  let finish!: () => void;
  const onSend = vi.fn((_text: string, press: MessagePress) => {
    press.saved();
    return new Promise<void>((resolve) => {
      finish = resolve;
    });
  });
  // The page takes no second press until the first one has ended.
  function Page() {
    const [sending, setSending] = useState(false);
    const send = async (...press: Parameters<typeof onSend>) => {
      setSending(true);
      await onSend(...press);
      setSending(false);
    };
    return <Composer {...defaults} sending={sending} onSend={(...press) => void send(...press)} />;
  }
  render(<Page />);
  const draft = screen.getByRole('textbox', { name: 'Message' });
  await actor.type(draft, '  My unfinished draft  ');
  const button = screen.getByRole('button', { name: messages[0].name });
  expect(onSend).not.toHaveBeenCalled();
  await actor.dblClick(button);
  expect(onSend).toHaveBeenCalledExactlyOnceWith(messages[0].text, aPress);
  expect(draft).toHaveValue('  My unfinished draft  ');
  expect(button).toBeDisabled();
  await act(async () => finish());
  expect(button).toBeEnabled();
  expect(draft).toHaveValue('  My unfinished draft  ');
});

it.each([
  { busy: true },
  { running: true },
  { sending: true },
  { status: 'waiting_approval' as const },
  { status: 'deleted' as const },
  { inputAvailability: { allowed: false } },
])('holds shortcuts behind the same conversation guard: %j', async (override) => {
  const onSend = vi.fn();
  render(<Composer {...defaults} {...override} onSend={onSend} />);
  const button = screen.getByRole('button', { name: messages[0].name });
  expect(button).toBeDisabled();
  await userEvent.setup().click(button);
  expect(onSend).not.toHaveBeenCalled();
});

it('shows descriptions on hover and focus, dismisses with Escape and never sends from a preview', async () => {
  const onSend = vi.fn();
  const actor = userEvent.setup();
  render(<QuickMessages messages={messages} disabled={false} onSend={onSend} />);
  const button = screen.getByRole('button', { name: messages[0].name });
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  await actor.hover(button);
  expect(screen.getByRole('tooltip')).toHaveTextContent(messages[0].description);
  await actor.unhover(button);
  await waitFor(() => expect(screen.queryByRole('tooltip')).not.toBeInTheDocument());
  await actor.tab();
  expect(button).toHaveFocus();
  expect(screen.getByRole('tooltip')).toBeVisible();
  expect(button).toHaveAccessibleDescription(messages[0].description);
  await actor.keyboard('{Escape}');
  expect(screen.queryByRole('tooltip')).not.toBeInTheDocument();
  expect(onSend).not.toHaveBeenCalled();
});

it('shows only the latest description when focus and hover are on different shortcuts', async () => {
  const actor = userEvent.setup();
  render(
    <QuickMessages
      disabled={false}
      onSend={vi.fn()}
      messages={[
        ...messages,
        { name: 'Contribute', description: 'Ready artifacts', text: 'Collect artifacts' },
      ]}
    />,
  );
  await actor.tab();
  expect(screen.getByRole('button', { name: messages[0].name })).toHaveFocus();
  await actor.hover(screen.getByRole('button', { name: 'Contribute' }));
  expect(screen.getAllByRole('tooltip')).toHaveLength(1);
  expect(screen.getByRole('tooltip')).toHaveTextContent('Ready artifacts');
});
