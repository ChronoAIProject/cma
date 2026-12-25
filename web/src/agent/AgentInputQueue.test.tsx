import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AgentInputQueue } from './AgentInputQueue';
import type { MessageCommands } from './useAgentMessages';
import {
  changeInput,
  noInput,
  onScreen,
  type ChangeResult,
  type Input,
  type InputEvent,
} from './live/input';

const NOW = 1000;
const after = (...events: readonly InputEvent[]) =>
  events.reduce((input: Input, event) => changeInput(input, event, NOW), noInput);
const listed = (revision = 1, text = 'Hello'): InputEvent => ({
  type: 'queue',
  rows: [{ commandId: 'cmd-1', responseId: 'resp-1', revision, text }],
});
const edited: InputEvent = { type: 'changed', key: 'edit-1', commandId: 'cmd-1', text: 'Better' };
const removed: InputEvent = { type: 'changed', key: 'remove-1', commandId: 'cmd-1' };
const answered = (key: string, result: ChangeResult): InputEvent => ({
  type: 'change-answered',
  key,
  result,
});
const busy = { state: 'refused', reason: 'Too many requests.' } as const;

/** What stands above the message box, from the state to the button. */
function show(...events: readonly InputEvent[]) {
  const messages = {
    send: vi.fn(),
    interruption: vi.fn(),
    act: vi.fn(),
    change: vi.fn(),
    repeatChange: vi.fn().mockResolvedValue(undefined),
    discardChange: vi.fn(),
    readListAgain: vi.fn(),
    attachBox: vi.fn(),
    boxEmptied: vi.fn(),
  } satisfies MessageCommands;
  const page = (input: Input) => (
    <AgentInputQueue
      controller={{ messages, listUnreadable: false }}
      input={input}
      waiting={onScreen(input).waiting}
      queue={{}}
      sandbox="running"
      box="empty"
      find={() => null}
      mayTakeFocus={() => false}
      showEdits
      disabled={false}
      onEditing={() => {}}
    />
  );
  const { rerender } = render(page(after(...events)));
  return { messages, change: (...next: readonly InputEvent[]) => rerender(page(after(...next))) };
}
const button = (name: string) => screen.getByRole('button', { name });

it.each([
  ['waits', []],
  ['needs a review', [{ type: 'observed', commandId: 'cmd-1', notice: 'review' }]],
  ['is lost', [{ type: 'observed', commandId: 'cmd-1', notice: 'uncertain' }]],
  [
    'has no status either',
    [
      { type: 'queue', rows: [] },
      { type: 'observed', commandId: 'cmd-1', notice: 'unknown' },
    ],
  ],
  ['has left the list', [{ type: 'queue', rows: [] }]],
] as const)('lets a person repeat an edit without an answer if its message %s', async (_, next) => {
  const lost = answered('edit-1', { state: 'unconfirmed' });
  const { messages } = show(listed(), edited, lost, ...next);
  // Only a new edit has to wait for the server.
  expect(button('Edit queued message content')).toHaveAttribute('aria-disabled', 'true');
  expect(screen.queryByRole('button', { name: 'Dismiss draft' })).toBeNull();
  await userEvent.click(button('Retry edit'));
  expect(messages.repeatChange).toHaveBeenCalledExactlyOnceWith('edit-1');
});

it.each([
  ['waits', []],
  [
    'has no status either',
    [
      { type: 'queue', rows: [] },
      { type: 'observed', commandId: 'cmd-1', notice: 'unknown' },
    ],
  ],
] as const)(
  'lets a person repeat a removal without an answer if its message %s',
  async (_, next) => {
    const lost = answered('remove-1', { state: 'unconfirmed' });
    const { messages } = show(listed(), removed, lost, ...next);
    await userEvent.click(button('Retry removal'));
    expect(messages.repeatChange).toHaveBeenCalledExactlyOnceWith('remove-1');
  },
);

it('says that the message has changed since the edit that can go out anew', async () => {
  const refused = [listed(), edited, answered('edit-1', { ...busy, anew: true })];
  const { messages, change } = show(...refused);
  expect(screen.getByRole('alert')).toHaveTextContent(
    /^This edit was not applied\. Too many requests\.$/,
  );
  change(...refused, listed(2, 'From another tab'));
  expect(screen.getByText('From another tab')).toBeVisible();
  expect(screen.getByRole('alert')).toHaveTextContent(
    'This edit was not applied. Too many requests. This message has changed since your edit. Compare the two before you try again.',
  );
  await userEvent.click(button('Retry edit'));
  expect(messages.repeatChange).toHaveBeenCalledExactlyOnceWith('edit-1');
});

it('can still remove a message whose edit was refused, and keeps the text beside it', async () => {
  const refused = [listed(), edited, answered('edit-1', { ...busy, anew: true })];
  const { messages, change } = show(...refused);
  await userEvent.click(button('Remove queued message 1'));
  expect(messages.change).toHaveBeenCalledExactlyOnceWith('cmd-1', { revision: 1 });
  // The row is about the removal now.
  change(...refused, removed, answered('remove-1', { state: 'unconfirmed' }));
  expect(screen.queryByRole('button', { name: 'Retry edit' })).toBeNull();
  await userEvent.click(button('Retry removal'));
  expect(messages.repeatChange).toHaveBeenCalledExactlyOnceWith('remove-1');
  expect(screen.getByRole('textbox', { name: 'Unapplied edit' })).toHaveValue('Better');
  await userEvent.click(button('Dismiss draft'));
  expect(messages.discardChange).toHaveBeenCalledExactlyOnceWith('edit-1');
});

it('asks to compare an edit with its message only while the message is there', async () => {
  const elsewhere = [listed(), edited, answered('edit-1', { state: 'unknown' })];
  const { change } = show(...elsewhere);
  const saved = screen.getByRole('region', { name: 'Unapplied queued edits' });
  expect(saved).toHaveTextContent(
    'We can’t tell whether this edit was applied. Compare it with the message.',
  );
  change(
    ...elsewhere,
    { type: 'queue', rows: [] },
    { type: 'ended', commandId: 'cmd-1', outcome: 'cancelled' },
  );
  // The row leaves with a short animation.
  await waitFor(() => expect(screen.queryByText('Hello')).toBeNull());
  expect(saved).toHaveTextContent('We can’t tell whether this edit was applied.');
  expect(saved).not.toHaveTextContent('Compare it');
});

it.each(['refused', 'unknown'] as const)('can put away a removal that is %s', async (state) => {
  const { messages } = show(listed(), removed, answered('remove-1', { state }));
  expect(screen.getByRole('alert')).toBeVisible();
  await userEvent.click(button('Dismiss'));
  expect(messages.discardChange).toHaveBeenCalledExactlyOnceWith('remove-1');
});
