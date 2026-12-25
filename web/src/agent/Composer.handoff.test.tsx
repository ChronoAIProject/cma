import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import type { UploadAttachment } from './attachments';
import { Composer } from './Composer';
import type { MessagePress } from './ComposerProps';
import { useAgentDraft } from './draft';
import { readAgentDraft, saveAgentDraft } from './draftStorage';
import { agentClient } from '../test/agent';
import { aPress } from './messagePress.fixture';

const props = {
  status: 'ready' as const,
  running: false,
  busy: false,
  inputAvailability: { allowed: true },
  onStop: vi.fn(),
};

/** What the page is told about each press. The test decides when the message is saved. */
function pressed() {
  const presses: MessagePress[] = [];
  const send = vi.fn((_text: string, press: MessagePress) => void presses.push(press));
  return { presses, send };
}

const uploaded = (file: File) => ({
  id: file.name,
  agentId: 'agt_1',
  name: file.name,
  path: `/home/attachments/agt_1/${file.name}`,
  size: file.size,
  mediaType: file.type,
  sha256: 'a'.repeat(64),
});

it.each(['click', 'enter'])(
  'keeps the exact text after %s until the message is saved',
  (method) => {
    const { presses, send } = pressed();
    render(<Composer {...props} onSend={send} />);
    const field = screen.getByRole('textbox', { name: 'Message' });
    const text = '  Exact draft\nwith whitespace  ';
    fireEvent.change(field, { target: { value: text } });
    if (method === 'click') fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
    else fireEvent.keyDown(field, { key: 'Enter' });
    expect(send).toHaveBeenCalledExactlyOnceWith(
      'Exact draft\nwith whitespace',
      expect.objectContaining({ verified: undefined }),
    );
    expect(field).toHaveValue(text);
    expect(presses[0]!.current()).toBe(true);
    act(() => presses[0]!.saved());
    expect(field).toHaveValue('');
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  },
);

it('shows that a press is not finished and takes no second one', () => {
  const { send } = pressed();
  const view = render(<Composer {...props} onSend={send} />);
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Send this once' } });
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  view.rerender(<Composer {...props} sending onSend={send} />);
  const button = screen.getByRole('button', { name: 'Send message' });
  expect(button).toHaveAttribute('aria-busy', 'true');
  expect(button).toBeDisabled();
  fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
  fireEvent.keyDown(field, { key: 'Enter' });
  expect(send).toHaveBeenCalledOnce();
  expect(field).toBeEnabled();
  view.rerender(<Composer {...props} onSend={send} />);
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
});

it('gives the message box the focus when the keyboard has pressed the button', async () => {
  const user = userEvent.setup();
  const { presses, send } = pressed();
  const held = vi.fn<(held: boolean) => void>();
  render(<Composer {...props} onSend={send} onFocusHeld={held} />);
  const field = screen.getByRole('textbox', { name: 'Message' });
  const button = screen.getByRole('button', { name: 'Send message' });
  await user.type(field, 'First question');
  while (document.activeElement !== button) await user.tab();
  await user.keyboard('{Enter}');
  expect(send).toHaveBeenCalledOnce();
  expect(field).toHaveFocus();
  expect(held).toHaveBeenLastCalledWith(true);
  // The key is still down. That is no second press, and nobody uses the box.
  fireEvent.keyDown(field, { key: 'Enter', repeat: true });
  expect(send).toHaveBeenCalledOnce();
  expect(held).toHaveBeenLastCalledWith(true);
  act(() => presses[0]!.saved());
  expect(field).toHaveFocus();
  await user.type(field, 'S');
  expect(held).toHaveBeenLastCalledWith(false);
});

it('leaves the focus where it is after a tap or a click, which would open a keyboard', async () => {
  const { send } = pressed();
  const held = vi.fn<(held: boolean) => void>();
  render(<Composer {...props} onSend={send} onFocusHeld={held} />);
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'First question' } });
  // From a text field, the simulated browser would take the click for a keyboard press.
  act(() => field.blur());
  await userEvent.setup().click(screen.getByRole('button', { name: 'Send message' }));
  expect(send).toHaveBeenCalledOnce();
  expect(field).not.toHaveFocus();
  expect(held).not.toHaveBeenCalledWith(true);
});

it('leaves the focus at the button if the press has sent nothing', async () => {
  const user = userEvent.setup();
  const { send } = pressed();
  const held = vi.fn<(held: boolean) => void>();
  render(<Composer {...props} availableCommands={[]} onSend={send} onFocusHeld={held} />);
  await user.type(screen.getByRole('textbox', { name: 'Message' }), '/unknown');
  const button = screen.getByRole('button', { name: 'Send message' });
  while (document.activeElement !== button) await user.tab();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('alert')).toHaveTextContent('This command is not available');
  expect(send).not.toHaveBeenCalled();
  expect(button).toHaveFocus();
  expect(held).not.toHaveBeenCalledWith(true);
});

it('does not take away what was written after the press', () => {
  const { presses, send } = pressed();
  render(<Composer {...props} onSend={send} />);
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Pressed text' } });
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  fireEvent.change(field, { target: { value: 'Pressed text, and more' } });
  expect(presses[0]!.current()).toBe(false);
  act(() => presses[0]!.saved());
  expect(field).toHaveValue('Pressed text, and more');
});

it('takes the files away with their message and keeps later ones', async () => {
  const { presses, send } = pressed();
  const upload = vi.fn<UploadAttachment>(async (file) => uploaded(file));
  render(<Composer {...props} uploadAttachment={upload} onSend={send} />);
  const field = screen.getByRole('textbox');
  fireEvent.change(field, { target: { value: 'Review my file' } });
  fireEvent.drop(field, { dataTransfer: { files: [new File(['first'], 'first.txt')] } });
  await screen.findByText('Ready');
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  expect(send).toHaveBeenCalledExactlyOnceWith(
    expect.stringContaining('/home/attachments/agt_1/first.txt'),
    aPress,
  );
  expect(screen.getByRole('list', { name: 'Attachments' })).toBeVisible();
  act(() => presses[0]!.saved());
  expect(field).toHaveValue('');
  expect(screen.queryByRole('list', { name: 'Attachments' })).not.toBeInTheDocument();

  fireEvent.change(field, { target: { value: 'Next draft' } });
  fireEvent.drop(field, { dataTransfer: { files: [new File(['next'], 'next.txt')] } });
  await waitFor(() => expect(screen.getByText('Ready')).toBeInTheDocument());
  act(() => presses[0]!.saved());
  expect(field).toHaveValue('Next draft');
  expect(screen.getByText('next.txt')).toBeInTheDocument();
  expect(upload).toHaveBeenCalledTimes(2);
});

it('takes text and files out of the draft at once, because the page can be gone before it draws', () => {
  const client = agentClient();
  const { presses, send } = pressed();
  const id = `att_${'b'.repeat(64)}`;
  const path = `/home/attachments/agt_1/${id}/first.txt`;
  const description = { name: 'first.txt', size: 5, mediaType: 'text/plain' };
  const first = uploaded(new File(['first'], 'first.txt', { type: 'text/plain' }));
  saveAgentDraft('owner', 'agt_1', {
    revision: 'one',
    content: 'Review my file',
    attachments: [{ key: 'first', status: 'ready', description, uploaded: { ...first, id, path } }],
  });
  function Surface() {
    return <Composer {...props} draft={useAgentDraft(client, 'owner', 'agt_1')} onSend={send} />;
  }
  render(<Surface />);
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  let left!: ReturnType<typeof readAgentDraft>;
  act(() => {
    presses[0]!.saved();
    left = readAgentDraft('owner', 'agt_1');
  });
  expect(left).toMatchObject({ content: '', attachments: [] });
});

it('leaves the draft of another Agent, and of a later visit, alone', () => {
  const client = agentClient();
  const { presses, send } = pressed();
  function Surface({ agentId }: { agentId: string }) {
    const draft = useAgentDraft(client, 'owner', agentId);
    return <Composer key={agentId} {...props} draft={draft} onSend={send} />;
  }
  const view = render(<Surface agentId="agt_1" />);
  const field = () => screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field(), { target: { value: 'Same text' } });
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  view.rerender(<Surface agentId="agt_2" />);
  fireEvent.change(field(), { target: { value: 'Same text' } });
  expect(presses[0]!.current()).toBe(false);
  act(() => presses[0]!.saved());
  expect(field()).toHaveValue('Same text');
  view.rerender(<Surface agentId="agt_1" />);
  expect(field()).toHaveValue('Same text');
  act(() => presses[0]!.saved());
  expect(field()).toHaveValue('Same text');
  expect(send).toHaveBeenCalledOnce();
});
