import { ApiError } from '@cma/client';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Console } from './Console';
import { accessRequests } from './agent/accessRequests';
import { harness, json } from './agent/transport/controller.fixture';
import { CmaClientProvider } from './api/context';
import { connectionClient } from './connections/client';
import { deferred } from './data/testing/deferred.test-support';
import { AGENT_DETAIL } from './test/agent';
import { sandboxFixture } from './test/hierarchy';
import { renderAgentRoute } from './test/renderAgentRoute';

beforeEach(() => {
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: AGENT_DETAIL.updatedAt,
    services: [],
  });
});
afterEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  vi.restoreAllMocks();
});

async function openConsole() {
  const h = harness();
  const state = { stopped: false, restartAvailable: false };
  const readAgent = vi.spyOn(h.client, 'readAgent').mockImplementation(async () => ({
    ...AGENT_DETAIL,
    status: state.stopped ? 'stopped' : 'ready',
    // As the server does it: only for an Agent that has stopped.
    ...(state.stopped && { restartAvailable: state.restartAvailable }),
  }));
  const stopAgent = vi.fn(async (...request: Parameters<typeof h.client.stopAgent>) => {
    void request;
    state.stopped = true;
  });
  h.client.stopAgent = stopAgent;
  const sandbox = { ...sandboxFixture(), owner: 'alice' };
  h.client.readSandbox = async () => sandbox;
  const listSandboxes = vi
    .spyOn(h.client, 'listSandboxes')
    .mockImplementation(async () => ({ items: [sandbox] }));
  const draw = (visible = true) => (
    <CmaClientProvider client={h.client}>
      <Console
        user={{
          id: 'alice',
          handle: 'Alice',
          visitor: false,
          capabilities: ['use_own_sandboxes'],
        }}
        route={{ kind: 'agent', agentId: 'agt_1' }}
        authEpoch={1}
        visible={visible}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
    </CmaClientProvider>
  );
  const view = await renderAgentRoute(() => render(draw()));
  await waitFor(() => expect(h.streaming).toBe(true));
  return { h, state, view, draw, readAgent, stopAgent, listSandboxes };
}

async function openStopDialog() {
  fireEvent.click(await screen.findByRole('button', { name: 'More Agent actions' }));
  fireEvent.click(screen.getByRole('menuitem', { name: 'Stop agent' }));
  return screen.findByRole('dialog', { name: 'Stop Agent' });
}

async function confirmStop() {
  const dialog = await openStopDialog();
  await act(async () => within(dialog).getByRole('button', { name: 'Stop Agent' }).click());
}

it('stops the Agent from its header without reloading the open conversation', async () => {
  const { h, readAgent, stopAgent, listSandboxes } = await openConsole();
  const title = screen.getByRole('heading', { name: 'Agent one' });
  const composer = screen.getByRole('textbox', { name: 'Message' });
  const reads = () => [
    h.snapshot.mock.calls.length,
    vi.mocked(h.client.readAgentTranscript).mock.calls.length,
  ];
  const before = reads();
  const agentReads = readAgent.mock.calls.length;
  const hierarchyReads = listSandboxes.mock.calls.length;
  await confirmStop();
  expect(stopAgent).toHaveBeenCalledOnce();
  await screen.findByRole('dialog', { name: 'Agent stopped' });
  expect(readAgent.mock.calls.length).toBeGreaterThan(agentReads);
  expect(listSandboxes.mock.calls.length).toBeGreaterThan(hierarchyReads);
  await act(async () => screen.getByText('Done', { selector: 'button' }).click());
  expect(await within(screen.getByRole('banner')).findByText('Agent stopped')).toBeVisible();
  await act(async () => h.durable(1, { type: 'stopped', reason: 'Owner requested stop' }));
  expect(screen.getByRole('heading', { name: 'Agent one' })).toBe(title);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
  expect(composer).toBeDisabled();
  expect(composer).toHaveAttribute(
    'placeholder',
    'This Agent has stopped and cannot be restarted.',
  );
  expect(reads()).toEqual(before);
  expect(h.cancel).not.toHaveBeenCalled();
});

/** Sends a message and gives what refuses it, because the Agent has stopped. */
async function sendUnanswered(h: ReturnType<typeof harness>) {
  const refusal = deferred<Response>();
  h.post.mockReturnValue(refusal.promise);
  const composer = screen.getByRole('textbox', { name: 'Message' });
  await waitFor(() => expect(composer).toBeEnabled());
  fireEvent.change(composer, { target: { value: 'Rejected after stopping' } });
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Send message' })));
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  return () =>
    act(async () =>
      refusal.resolve(
        json(
          {
            error: {
              type: 'invalid_request_error',
              code: 'agent_not_ready',
              message: 'Agent is stopped.',
              param: null,
            },
          },
          409,
        ),
      ),
    );
}

it('explains a message refused because the Agent stopped while it was being sent', async () => {
  const { h } = await openConsole();
  const refuse = await sendUnanswered(h);
  await act(async () => h.durable(1, { type: 'stopped', reason: 'Owner requested stop' }));
  await refuse();
  await screen.findByText('This Agent has stopped.');
  expect(h.post).toHaveBeenCalledOnce();
});

it('names the restart at a message if the owner has stopped the Agent meanwhile', async () => {
  const { h, state } = await openConsole();
  state.restartAvailable = true;
  const refuse = await sendUnanswered(h);
  await confirmStop();
  await screen.findByRole('dialog', { name: 'Agent stopped' });
  await act(async () => screen.getByText('Done', { selector: 'button' }).click());
  await refuse();
  await screen.findByText('This Agent has stopped. Use Restart Agent to continue.');
  expect(h.post).toHaveBeenCalledOnce();
});

it.each(['idempotency_in_flight', 'idempotency_recovery_required'])(
  'repeats a Stop refused with %s under its original key after the dialog is reopened',
  async (code) => {
    const { stopAgent } = await openConsole();
    stopAgent.mockRejectedValueOnce(new ApiError(409, 'The command has not settled.', code));
    await confirmStop();
    await screen.findByText('The command has not settled.');
    await act(async () => screen.getByText('Close', { selector: 'button' }).click());
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    await confirmStop();
    expect(stopAgent).toHaveBeenCalledTimes(2);
    expect(stopAgent.mock.calls[1]).toEqual(stopAgent.mock.calls[0]);
  },
);

it('withdraws an open Stop confirmation while Agent access is being checked', async () => {
  const { view, draw, stopAgent } = await openConsole();
  const confirm = within(await openStopDialog()).getByRole('button', { name: 'Stop Agent' });
  await act(async () => view.rerender(draw(false)));
  await act(async () => fireEvent.click(confirm));
  expect(stopAgent).not.toHaveBeenCalled();
});
