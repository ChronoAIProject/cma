import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { it, expect, vi } from 'vitest';
import { Composer } from './Composer';
import type { ComposerProps } from './ComposerProps';
import { aPress } from './messagePress.fixture';

function readyComposer(props: Partial<ComposerProps> = {}) {
  return (
    <Composer
      status="ready"
      running={false}
      inputAvailability={{ allowed: true }}
      busy={false}
      quickMessages={[
        { name: 'Review the export', description: 'Check the result', text: 'Review the export.' },
      ]}
      onSend={vi.fn()}
      onStop={vi.fn()}
      {...props}
    />
  );
}

const held = { allowed: false, notice: 'Sandbox work is in progress.' };
const messageField = () => screen.getByRole('textbox', { name: 'Message' });
const sendButton = () => screen.getByRole('button', { name: 'Send message' });
const quickSend = () => screen.getByRole('button', { name: 'Review the export' });

it('keeps a draft editable while every submission path respects the input hold', async () => {
  const user = userEvent.setup();
  const onSend = vi.fn();
  render(readyComposer({ inputAvailability: held, onSend }));
  const field = messageField();
  await user.type(field, 'Keep this draft');
  expect(field).toHaveAttribute('placeholder', 'Keep a draft until sending is available');
  expect(sendButton()).toBeDisabled();
  expect(quickSend()).toBeDisabled();
  await user.click(sendButton());
  await user.click(quickSend());
  await user.click(field);
  await user.keyboard('{Enter}');
  fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
  expect(onSend).not.toHaveBeenCalled();
  expect(field).toHaveValue('Keep this draft');
});

it.each([
  ['in-box', 0],
  ['elsewhere', 1],
] as const)('shows a press whose text is %s, and "Draft only" %i times', (text, drafts) => {
  const waiting = { text, onTextChange: vi.fn() };
  const view = render(readyComposer());
  fireEvent.change(messageField(), { target: { value: 'In the box' } });
  view.rerender(readyComposer({ sending: true, waiting }));
  expect(sendButton()).toHaveAttribute('aria-busy', 'true');
  expect(sendButton()).toBeDisabled();
  expect(screen.queryAllByText('Draft only')).toHaveLength(drafts);
  waiting.onTextChange.mockClear();
  fireEvent.change(messageField(), { target: { value: 'In the box, and more' } });
  expect(waiting.onTextChange).toHaveBeenCalledOnce();
});

it('keeps focus and the held draft on release and clears it only once the message is saved', async () => {
  const user = userEvent.setup();
  const onSend = vi.fn<ComposerProps['onSend']>();
  const view = render(readyComposer({ onSend, inputAvailability: held }));
  const field = messageField();
  await user.type(field, 'Keep this draft');
  expect(screen.getByText('Draft only')).toBeVisible();
  expect(field).toHaveAccessibleDescription(/Draft only/);
  expect(sendButton()).toHaveAccessibleDescription(/Draft only/);
  view.rerender(readyComposer({ onSend }));
  expect(field).toHaveFocus();
  expect(field).toHaveValue('Keep this draft');
  expect(screen.queryByText('Draft only')).not.toBeInTheDocument();
  expect(field).not.toHaveAccessibleDescription();
  expect(sendButton()).not.toHaveAccessibleDescription(/Draft only/);
  expect(sendButton()).toBeEnabled();
  await user.keyboard('{Enter}');
  expect(onSend).toHaveBeenCalledExactlyOnceWith('Keep this draft', aPress);
  expect(field).toHaveValue('Keep this draft');
  const submission = onSend.mock.calls[0];
  if (!submission) throw new Error('Expected a submitted draft');
  act(submission[1].saved);
  expect(field).toHaveValue('');
  expect(field).toHaveAttribute('placeholder', 'Reply to Chrono Agent…');
  expect(sendButton()).toBeDisabled();
});

it.each(['queue', 'interrupt'] as const)(
  'shows the approval restriction ahead of the %s prompt during an active turn',
  async (steeringMode) => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    const running = { running: true, queueWhileRunning: true, steeringMode, onSend };
    const view = render(readyComposer({ ...running, status: 'working' }));
    const field = messageField();
    await user.type(field, 'Keep this draft');

    view.rerender(readyComposer({ ...running, status: 'waiting_approval' }));

    expect(field).toBeDisabled();
    expect(field).toHaveValue('Keep this draft');
    expect(field).toHaveAttribute('placeholder', 'Resolve the approval to continue.');
    expect(
      screen.getByRole('button', { name: /^(Queue message|Interrupt with message)$/ }),
    ).toBeDisabled();
    expect(onSend).not.toHaveBeenCalled();
  },
);

it('holds a V2 Queue draft until input is available and keeps legacy Stop available', async () => {
  const user = userEvent.setup();
  const onStop = vi.fn();
  const onSend = vi.fn<ComposerProps['onSend']>((_text, { saved }) => saved());
  const running = {
    status: 'working',
    running: true,
    onSend,
    onStop,
  } satisfies Partial<ComposerProps>;
  const view = render(
    readyComposer({ ...running, queueWhileRunning: true, inputAvailability: held }),
  );
  const field = messageField();
  await user.type(field, 'Queue this draft');
  const queue = screen.getByRole('button', { name: 'Queue message' });
  expect(queue).toBeDisabled();
  await user.keyboard('{Enter}');
  expect(field).toHaveValue('Queue this draft');
  expect(onSend).not.toHaveBeenCalled();
  view.rerender(readyComposer({ ...running, queueWhileRunning: true }));
  expect(queue).toBeEnabled();
  await user.click(queue);
  expect(onSend).toHaveBeenCalledExactlyOnceWith('Queue this draft', aPress);
  view.rerender(readyComposer(running));
  await user.type(field, 'Keep this follow-up');
  expect(screen.getByText('Draft only')).toBeVisible();
  expect(field).toHaveAccessibleDescription(/Draft only/);
  await user.keyboard('{Enter}');
  expect(onSend).toHaveBeenCalledOnce();
  await user.click(screen.getByRole('button', { name: 'Stop response' }));
  expect(onStop).toHaveBeenCalledOnce();
  expect(field).toHaveValue('Keep this follow-up');
  view.rerender(readyComposer({ onSend }));
  expect(screen.queryByText('Draft only')).toBeNull();
  expect(sendButton()).toBeEnabled();
  expect(field).toHaveValue('Keep this follow-up');
});

it('holds unavailable Interrupt paths and reserves first-text verification for the ordinary draft', async () => {
  const user = userEvent.setup();
  const onSend = vi.fn();
  const start = vi.fn();
  const firstTextSend = { available: true, pending: false, cancel: vi.fn(), start };
  const view = render(
    readyComposer({
      onSend,
      firstTextSend,
      status: 'working',
      running: true,
      queueWhileRunning: true,
      steeringMode: 'interrupt',
      controlsUnavailable: true,
    }),
  );
  const field = messageField();
  await user.type(field, 'Write a follow-up');
  expect(screen.getByRole('button', { name: 'Interrupt with message' })).toBeDisabled();
  expect(quickSend()).toBeDisabled();
  await user.keyboard('{Enter}');
  await user.click(quickSend());
  expect(start).not.toHaveBeenCalled();
  expect(onSend).not.toHaveBeenCalled();

  view.rerender(readyComposer({ onSend, inputAvailability: held, firstTextSend }));
  expect(sendButton()).toBeEnabled();
  expect(quickSend()).toBeDisabled();
  await user.click(quickSend());
  expect(start).not.toHaveBeenCalled();
  await user.click(sendButton());
  expect(start).toHaveBeenCalledOnce();
  expect(onSend).not.toHaveBeenCalled();
  expect(field).toHaveValue('Write a follow-up');
});
