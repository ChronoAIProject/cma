import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import './test/connectedAccounts';
import { taskExperience } from './test/taskExperience';
import { prepareAgentRoute } from './test/renderAgentRoute';
import { consoleDraftFixture } from './test/consoleDraft.fixture';
import { harness } from './agent/transport/controller.fixture';
import { agentDraftKey, saveAgentDraft } from './agent/draftStorage';
import type { UploadedAttachment } from './agent/attachments';

const owner = 'owner';
const agent = 'agt_1';
const draftKey = () => agentDraftKey(owner, agent);
const flush = () => act(() => vi.advanceTimersByTimeAsync(0));
const field = () => screen.getByRole('textbox', { name: 'Message' });
const send = () => screen.getByRole('button', { name: 'Send message' });
const retry = () => fireEvent.click(screen.getByRole('button', { name: 'Retry draft storage' }));

beforeEach(() => {
  vi.useFakeTimers();
  sessionStorage.clear();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  sessionStorage.clear();
});

function uploaded(name = 'notes.txt'): UploadedAttachment {
  const id = `att_${'a'.repeat(64)}`;
  return {
    id,
    agentId: agent,
    name,
    path: `/home/attachments/${agent}/${id}/${name}`,
    size: 5,
    mediaType: 'text/plain',
    sha256: 'b'.repeat(64),
  };
}

function fixture() {
  const transport = harness();
  transport.currentUser.mockResolvedValue(owner);
  const test = consoleDraftFixture({
    agentTransport: transport.client.agentTransport,
    taskExperience: taskExperience(owner),
    readAgentTranscript: async () => ({ agentId: agent, throughSeq: 0, turns: [] }),
  });
  test.uploadAttachment.mockResolvedValue(uploaded());
  const fault = { read: false };
  const get = Storage.prototype.getItem;
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(function (this: Storage, key) {
    if (this === sessionStorage && key === draftKey() && fault.read)
      throw new DOMException('Draft temporarily unavailable', 'SecurityError');
    return get.call(this, key);
  });
  return { ...test, transport, fault };
}

it('brings nothing that was sent back into the message box after the storage retry', async () => {
  const f = fixture();
  await prepareAgentRoute();
  const view = render(f.show());
  await act(async () => vi.dynamicImportSettled());
  await flush();
  expect(f.transport.streaming).toBe(true);
  fireEvent.change(field(), { target: { value: 'Already accepted with an attachment' } });
  fireEvent.drop(field(), {
    dataTransfer: { files: [new File(['notes'], 'notes.txt', { type: 'text/plain' })] },
  });
  await flush();
  const attachments = screen.getByRole('list', { name: 'Attachments' });
  expect(within(attachments).getByText('Ready', { exact: true })).toBeInTheDocument();
  expect(send()).toBeEnabled();
  fireEvent.click(send());
  await flush();
  expect(field()).toHaveValue('');
  expect(sessionStorage.getItem(draftKey())).toBeNull();
  expect(f.transport.post).toHaveBeenCalledOnce();
  view.unmount();

  f.fault.read = true;
  render(f.show());
  await act(async () => vi.dynamicImportSettled());
  await flush();
  expect(screen.getByText(/saved Agent draft could not be recovered/)).toBeInTheDocument();
  expect(field()).toHaveValue('');
  expect(send()).toBeDisabled();
  f.fault.read = false;
  retry();
  await flush();
  expect(field()).toHaveValue('');
  expect(screen.queryByRole('list', { name: 'Attachments' })).not.toBeInTheDocument();
  expect(send()).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Retry draft storage' })).not.toBeInTheDocument();
  expect(f.transport.post).toHaveBeenCalledOnce();
  expect(f.uploadAttachment).toHaveBeenCalledOnce();
  expect(f.transport.inputReceipt).not.toHaveBeenCalled();
  expect(f.transport.cancelQueued).not.toHaveBeenCalled();
});

it.each([undefined, 'another-command'])(
  'keeps a draft and its attachment when storage becomes readable (command: %s)',
  async (commandKey) => {
    const f = fixture();
    const content = 'Text of the draft';
    saveAgentDraft(owner, agent, {
      revision: 'local-draft-revision',
      content,
      attachments: [
        {
          key: 'ready-file',
          status: 'ready',
          description: { name: 'notes.txt', size: 5, mediaType: 'text/plain' },
          uploaded: uploaded(),
        },
      ],
      commandKey,
    });
    const saved = sessionStorage.getItem(draftKey());
    f.fault.read = true;
    render(f.show());
    await act(async () => vi.dynamicImportSettled());
    await flush();
    expect(screen.getByText(/saved Agent draft could not be recovered/)).toBeInTheDocument();
    expect(send()).toBeDisabled();
    f.fault.read = false;
    retry();
    await flush();
    expect(field()).toHaveValue(content);
    expect(screen.getByRole('list', { name: 'Attachments' })).toHaveTextContent('notes.txt');
    expect(sessionStorage.getItem(draftKey())).toBe(saved);
    expect(send()).toBeEnabled();
    expect(f.transport.post).not.toHaveBeenCalled();
    expect(f.uploadAttachment).not.toHaveBeenCalled();
  },
);
