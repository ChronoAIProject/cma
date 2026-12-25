import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import userEvent from '@testing-library/user-event';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../test/agent';
import { workspaceFixture, sandboxFixture } from '../test/hierarchy';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { AgentSurface } from './AgentSurface';
import { accessRequests } from './accessRequests';
import { conversationFromTranscript } from './conversation';
import { controller as controllerOf } from './AgentSurface.fixture';

const connected: ConnectionReport = {
  owner: 'owner',
  ready: true,
  checked_at: '2026-10-14T00:00:00Z',
  services: [],
};
function deferred<Value>() {
  let resolve!: (value: Value) => void;
  const promise = new Promise<Value>((done) => (resolve = done));
  return { promise, resolve };
}
const controller = () =>
  controllerOf({
    status: 'ready',
    detail: AGENT_DETAIL,
    workspace: workspaceFixture(),
    conversation: conversationFromTranscript(AGENT_TRANSCRIPT),
  });
function setup(overrides: Partial<React.ComponentProps<typeof AgentSurface>> = {}) {
  const props = {
    agentId: 'agt_1',
    viewerId: 'owner',
    controller: controller(),
    accessAuthorized: true,

    onNavigate: vi.fn(),
    ...overrides,
  };
  return { ...render(<AgentSurface {...props} />), props };
}
beforeEach(() => {
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  vi.spyOn(connectionClient, 'check').mockResolvedValue(connected);
});
afterEach(() => vi.restoreAllMocks());

it('allows Send during history loading after current connection and parent checks', async () => {
  const pending = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(pending.promise);
  const ready = controller();
  const view = setup({ controller: { ...ready, state: { status: 'loading' } } });
  expect(connectionClient.check).toHaveBeenCalledExactlyOnceWith(
    { type: 'agent', id: 'agt_1' },
    undefined,
    expect.any(AbortSignal),
  );
  await act(async () => pending.resolve(connected));
  expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
  view.rerender(
    <AgentSurface
      {...view.props}
      controller={{ ...ready, inputAvailability: { allowed: false } }}
    />,
  );
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Keep the draft' } });
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  if (ready.state.status !== 'ready') throw new Error('Ready fixture');
  view.rerender(
    <AgentSurface
      {...view.props}
      controller={{ ...ready, state: { ...ready.state, historyLoading: true } }}
    />,
  );
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  expect(connectionClient.check).toHaveBeenCalledOnce();
  const fresh = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(fresh.promise);
  fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
  expect(ready.messages.send).not.toHaveBeenCalled();
  await act(async () => fresh.resolve(connected));
  expect(ready.messages.send).toHaveBeenCalledExactlyOnceWith(
    'Keep the draft',
    undefined,
    undefined,
  );
  expect(connectionClient.check).toHaveBeenCalledTimes(2);
});

it('waits for the early check when Agent loading finishes first without launching another check', async () => {
  const pending = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(pending.promise);
  const ready = controller();
  const view = setup({ controller: { ...ready, state: { status: 'loading' } } });
  view.rerender(<AgentSurface {...view.props} controller={ready} />);
  fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Wait' } });
  expect(
    screen.queryByText('Verify the required connections to continue.'),
  ).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
  expect(ready.messages.send).not.toHaveBeenCalled();
  expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue('Wait');
  await act(async () => pending.resolve(connected));
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  expect(connectionClient.check).toHaveBeenCalledOnce();
});

it('preserves actual lifecycle notices while connection readiness is checked in the background', () => {
  vi.mocked(connectionClient.check).mockReturnValueOnce(new Promise(() => undefined));
  setup({
    controller: {
      ...controller(),
      inputAvailability: { allowed: false, notice: 'This sandbox is resuming.' },
    },
  });
  expect(screen.getByText('This sandbox is resuming.')).toBeInTheDocument();
  expect(
    screen.queryByText('Verify the required connections to continue.'),
  ).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
});

it('keeps connection failures actionable and retries without flashing a generic verification notice', async () => {
  vi.mocked(connectionClient.check).mockRejectedValueOnce(new Error('Connection check failed.'));
  const view = setup();
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Keep my draft' } });
  expect(await screen.findByText('Connection check failed.')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  const retry = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(retry.promise);
  fireEvent.click(screen.getByRole('button', { name: 'Retry connections' }));
  expect(
    screen.queryByText('Verify the required connections to continue.'),
  ).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  expect(field).toHaveValue('Keep my draft');
  expect(view.props.controller.messages.send).not.toHaveBeenCalled();
  await act(async () => retry.resolve(connected));
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  expect(field).toHaveValue('Keep my draft');
});

it('still prompts for confirmed missing services while leaving the draft unsent', async () => {
  vi.mocked(connectionClient.check).mockResolvedValue({
    ...connected,
    ready: false,
    services: [
      {
        service: 'provider',
        display_name: 'Provider',
        kind: 'codex',
        state: 'missing',
        connection_mode: 'hosted',
      },
    ],
  });
  const view = setup();
  fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
    target: { value: 'Keep my draft' },
  });
  expect(
    await screen.findByRole('dialog', { name: 'Connect required services' }),
  ).toBeInTheDocument();
  expect(await screen.findByText('Connection needed')).toBeInTheDocument();
  expect(view.props.controller.messages.send).not.toHaveBeenCalled();
  expect(
    screen.queryByText('Verify the required connections to continue.'),
  ).not.toBeInTheDocument();
});

it.each(['not authorized', 'uncertain', 'load refusal', 'wrong parent owner'] as const)(
  'does not check connections when %s is already known',
  async (reason) => {
    const ready = controller();
    const value =
      reason === 'wrong parent owner'
        ? {
            ...ready,
            progressObservation: {
              sandbox: { ...sandboxFixture(), owner: 'different-owner' },
              stale: false,
            },
          }
        : {
            ...ready,
            state:
              reason === 'load refusal'
                ? { status: 'error' as const, message: 'Access refused' }
                : { status: 'loading' as const },
          };
    setup({
      controller: value,
      accessAuthorized: reason !== 'not authorized',
      accessUncertain: reason === 'uncertain',
    });
    await act(async () => undefined);
    expect(connectionClient.check).not.toHaveBeenCalled();
    expect(ready.messages.send).not.toHaveBeenCalled();
  },
);

it('keeps compatibility clients on the existing ready-state connection check', async () => {
  const ready = controller();
  const view = setup({
    accessAuthorized: false,
    controller: { ...ready, state: { status: 'loading' } },
  });
  expect(connectionClient.check).not.toHaveBeenCalled();
  view.rerender(<AgentSurface {...view.props} controller={ready} />);
  await waitFor(() => expect(connectionClient.check).toHaveBeenCalledOnce());
});

it.each(['owner', 'target', 'client', 'uncertain', 'refusal', 'unmount'] as const)(
  'cancels an early check on %s change and ignores its late ready result',
  async (change) => {
    const old = deferred<ConnectionReport>();
    const next = deferred<ConnectionReport>();
    vi.mocked(connectionClient.check)
      .mockReturnValueOnce(old.promise)
      .mockReturnValue(next.promise);
    const ready = controller();
    const view = setup({
      lifecycleClient: agentClient(),
      controller: { ...ready, state: { status: 'loading' } },
    });
    const signal = vi.mocked(connectionClient.check).mock.calls[0]?.[2];
    if (change === 'unmount') view.unmount();
    else
      view.rerender(
        <AgentSurface
          {...view.props}
          controller={
            change === 'refusal'
              ? { ...ready, state: { status: 'error', message: 'Refused' } }
              : ready
          }
          {...(change === 'owner'
            ? { viewerId: 'new-owner' }
            : change === 'target'
              ? { agentId: 'agt_other' }
              : change === 'client'
                ? { lifecycleClient: agentClient() }
                : change === 'uncertain'
                  ? { accessUncertain: true }
                  : {})}
        />,
      );
    expect(signal?.aborted).toBe(true);
    await act(async () => old.resolve(connected));
    const field = screen.queryByRole('textbox', { name: 'Message' });
    if (field) {
      fireEvent.change(field, { target: { value: 'Must stay held' } });
      expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
    }
    expect(ready.messages.send).not.toHaveBeenCalled();
  },
);

it('drops a previously ready result when access becomes uncertain and requires a new check on return', async () => {
  const view = setup();
  await act(async () => undefined);
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Keep my message' } });
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  view.rerender(<AgentSurface {...view.props} accessUncertain />);
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  const next = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(next.promise);
  view.rerender(<AgentSurface {...view.props} />);
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
  await act(async () => next.resolve(connected));
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  expect(field).toHaveValue('Keep my message');
  expect(connectionClient.check).toHaveBeenCalledTimes(2);
});

it('rejects an early result for a different owner after the conversation finishes loading', async () => {
  vi.mocked(connectionClient.check).mockResolvedValue({ ...connected, owner: 'someone-else' });
  const ready = controller();
  const view = setup({ controller: { ...ready, state: { status: 'loading' } } });
  await act(async () => undefined);
  expect(view.props.controller.accountChanged).toHaveBeenCalledOnce();
  view.rerender(<AgentSurface {...view.props} controller={ready} />);
  fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
    target: { value: 'Not sent' },
  });
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
});

it('does not let a check for one account end the page of the next one', async () => {
  const early = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(early.promise);
  const { props, rerender } = setup();
  vi.mocked(connectionClient.check).mockResolvedValue({ ...connected, owner: 'next-owner' });
  rerender(<AgentSurface {...props} viewerId="next-owner" />);
  await act(async () => early.resolve(connected));
  expect(props.controller.accountChanged).not.toHaveBeenCalled();
});

it('shows an edit that came too late only while the owner is confirmed', async () => {
  const text = 'My unapplied draft';
  const ready = controller();
  const changes = [
    {
      key: 'edit-key',
      commandId: 'cmd_1',
      responseId: 'resp_1',
      revision: 1,
      text,
      phase: 'refused',
    },
  ] as const;
  vi.mocked(connectionClient.check).mockReturnValue(new Promise(() => {}));
  const view = setup({ controller: { ...ready, input: { ...ready.input, changes } } });
  const draft = () => screen.queryByRole('textbox', { name: 'Unapplied edit' });
  expect(draft()).toHaveValue(text);
  expect(draft()).toHaveAttribute('readonly');
  view.rerender(<AgentSurface {...view.props} accessUncertain />);
  expect(draft()).toBeNull();
  view.rerender(<AgentSurface {...view.props} accessAuthorized={false} />);
  expect(draft()).toBeNull();
  view.rerender(<AgentSurface {...view.props} />);
  expect(draft()).toHaveValue(text);
  const user = userEvent.setup();
  const copy = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
  await user.click(screen.getByRole('button', { name: 'Copy edit' }));
  expect(copy).toHaveBeenCalledExactlyOnceWith(text);
  await user.click(screen.getByRole('button', { name: 'Dismiss draft' }));
  expect(ready.messages.discardChange).toHaveBeenCalledExactlyOnceWith('edit-key');
  expect(ready.messages.change).not.toHaveBeenCalled();
  expect(ready.messages.send).not.toHaveBeenCalled();
});
