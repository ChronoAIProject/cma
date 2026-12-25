import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useMemo, useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../../api/context';
import { watchCurrentAccount } from '../../auth/retryMetadata';
import type { AuthProvider } from '../../auth/types';
import { connectionClient } from '../../connections/client';
import { bindAuthRuntime, createReadRuntime, registerReadAuthority } from '../../data/readRuntime';
import { AGENT_DETAIL, AGENT_USAGE } from '../../test/agent';
import { renderWithQueryClient } from '../../test/query';
import { accessRequests } from '../accessRequests';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import type { StopEvent } from '../live/stop';
import { binding, cursor, harness, incarnation, item, json, page } from './controller.fixture';
import { commandStatus, observation } from './controls.fixture';
import { useControlStatus } from './controlStatus';
import { deferred } from './load.test.fixture';

const agentId = 'agt_1';
const stop = () => screen.getByRole('button', { name: 'Stop response' });
const escape = () =>
  fireEvent.keyDown(screen.getByRole('textbox', { name: 'Message' }), { key: 'Escape' });
const firstTurn = { type: 'turn_started', turn_sequence: 1 };

function openFirstReply(purpose: 'setup' | 'task' = 'task', desktop = false) {
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: AGENT_DETAIL.createdAt,
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  const transport = harness();
  const { client } = transport;
  vi.spyOn(client, 'readAgent').mockResolvedValue({
    ...AGENT_DETAIL,
    desktop,
    status: 'working',
    firstMessage: {
      purpose,
      state: 'write_confirmed',
      queuedAt: AGENT_DETAIL.createdAt,
      turnSequence: 1,
    },
  });
  let interrupt!: () => Promise<void>;
  function Agent() {
    const controller = useAgentController(client, agentId, { viewerId: 'alice' });
    interrupt = controller.interrupt;
    return (
      <CmaClientProvider client={client}>
        <AgentSurface
          agentId={agentId}
          viewerId="alice"
          controller={controller}

          onNavigate={() => undefined}
        />
      </CmaClientProvider>
    );
  }
  return { transport, mount: () => render(<Agent />), captureStop: () => interrupt };
}

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it.each(['alice', 'another-account'])(
  'checks the account once on return for a failed Stop with account %s',
  async (nextAccount) => {
    const h = harness();
    const session = await h.client.agentTransport!.open(agentId);
    const intent = session!.journal.retainControl({
      key: 'failed-stop',
      responseId: 'resp_1',
      commandId: null,
      body: { turn_sequence: 1, expected_agent_revision: 10, command: { type: 'cancel' } },
    });
    session!.journal.acceptedControl(intent.key, 'cmd_control');
    h.command.mockResolvedValue(
      json({
        ...commandStatus(null),
        status: 'failed',
        failure: 'runtime_lost',
        delivery: 'runtime_lost',
      }),
    );
    const verified = (id: string) => ({
      status: 'authenticated' as const,
      user: { id, handle: 'Fixture', capabilities: [], visitor: false },
    });
    const reply = deferred<ReturnType<typeof verified>>();
    const provider: AuthProvider = {
      current: vi.fn().mockResolvedValueOnce(verified('alice')).mockReturnValue(reply.promise),
      signIn: vi.fn(),
      signOut: vi.fn(),
    };
    const runtime = createReadRuntime();
    bindAuthRuntime(provider, runtime);
    const release = registerReadAuthority(runtime, {
      viewer: 'alice',
      epoch: 0,
      canRead: () => true,
    });
    const changed = vi.fn(() => true);
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    const account = watchCurrentAccount(runtime, provider, vi.fn());
    function View() {
      const [delivery, setDelivery] = useState<string>();
      const live = useMemo(
        () => ({
          report: (event: StopEvent) => {
            if (event.type === 'delivery') setDelivery(event.result);
          },
          undelivered: [],
        }),
        [],
      );
      useControlStatus(
        session,
        {
          responseId: 'resp_1',
          commandId: 'cmd_input',
          turnSequence: 1,
        },
        changed,
        undefined,
        live,
      );
      return <output>{delivery}</output>;
    }
    const view = renderWithQueryClient(<View />, { queryClient: runtime.queryClient });
    try {
      await screen.findByText('failed');
      expect(h.command).toHaveBeenCalledOnce();
      expect(provider.current).toHaveBeenCalledOnce();
      hidden.mockReturnValue(true);
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
      expect(provider.current).toHaveBeenCalledOnce();
      hidden.mockReturnValue(false);
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
      await waitFor(() => expect(provider.current).toHaveBeenCalledTimes(2));
      expect(screen.getByText('failed')).toBeInTheDocument();
      await act(async () => reply.resolve(verified(nextAccount)));
      if (nextAccount === 'alice') {
        expect(changed).not.toHaveBeenCalled();
        expect(screen.getByText('failed')).toBeInTheDocument();
      } else {
        await waitFor(() => expect(changed).toHaveBeenCalledOnce());
      }
      expect(provider.current).toHaveBeenCalledTimes(2);
      expect(h.command).toHaveBeenCalledOnce();
      expect(h.snapshot).not.toHaveBeenCalled();
      expect(h.control).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      account.dispose();
      release();
      runtime.queryClient.clear();
    }
  },
);

it.each([
  ['task', false],
  ['setup', true],
] as const)(
  'stops the exact inline %s reply after a live binding on desktop=%s',
  async (purpose, desktop) => {
    const { transport, mount, captureStop } = openFirstReply(purpose, desktop);
    const availability = deferred<Response>();
    const admission = deferred<Response>();
    transport.observe.mockReturnValueOnce(availability.promise);
    transport.control.mockReturnValueOnce(admission.promise);
    mount();
    await waitFor(() => expect(transport.streaming).toBe(true));
    expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();
    await act(async () => transport.durable(1, firstTurn, binding));
    expect(stop()).toBeDisabled();
    expect(stop()).toHaveAccessibleDescription('Checking response controls…');
    escape();
    fireEvent.click(stop());
    expect(transport.control).not.toHaveBeenCalled();
    await act(async () => availability.resolve(json(observation())));
    expect(stop()).toBeEnabled();
    const staleStop = captureStop();
    fireEvent.click(stop());
    escape();
    fireEvent.click(screen.getByRole('button', { name: 'Stopping response' }));
    await waitFor(() => expect(transport.control).toHaveBeenCalledOnce());
    expect(transport.observe).toHaveBeenCalledOnce();
    const [responseId, request] = transport.control.mock.lastCall!;
    expect(responseId).toBe('resp_1');
    expect(JSON.parse(String(request?.body))).toEqual({
      command: { type: 'cancel' },
      expected_agent_revision: 10,
      turn_sequence: 1,
    });
    expect(new Headers(request?.headers).get('idempotency-key')).toBeTruthy();
    const originalReceipt = await transport.control.getMockImplementation()!(responseId, request);
    await act(async () => admission.resolve(originalReceipt));
    expect(screen.getByRole('button', { name: 'Stopping response' })).toBeDisabled();
    expect(screen.queryByText('Response interrupted', { exact: true })).not.toBeInTheDocument();
    await act(async () => {
      transport.durable(2, { type: 'turn_cancelled', turn_sequence: 1 });
      transport.durable(
        3,
        { type: 'turn_started', turn_sequence: 3 },
        {
          response_id: 'resp_successor',
          command_id: 'cmd_successor',
          turn_sequence: 3,
        },
      );
    });
    expect(stop()).toBeEnabled();
    await act(staleStop);
    expect(transport.control).toHaveBeenCalledOnce();
    expect(transport.post).not.toHaveBeenCalled();
  },
);

it.each([
  ['task', false],
  ['setup', true],
] as const)(
  'enables a bound %s reply from its head and clears Stop on completion on desktop=%s',
  async (purpose, desktop) => {
    const { transport, mount, captureStop } = openFirstReply(purpose, desktop);
    transport.head.mockResolvedValueOnce(
      json({
        object: 'cma.agent.event_head',
        schema_version: 1,
        agent_id: agentId,
        incarnation,
        through_cursor: cursor(1),
        active_turn: item(1, firstTurn, binding),
      }),
    );
    transport.snapshot.mockResolvedValueOnce(json(page([item(1, firstTurn, binding)], 1)));
    mount();
    await waitFor(() => expect(stop()).toBeEnabled());
    const staleStop = captureStop();
    await act(async () => transport.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
    expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();
    await act(staleStop);
    expect(transport.control).not.toHaveBeenCalled();
  },
);

it('enables Stop for a turn in the event snapshot while usage is pending', async () => {
  const { transport, mount } = openFirstReply();
  const usage = deferred<typeof AGENT_USAGE>();
  const readUsage = vi.spyOn(transport.client, 'readAgentUsage').mockReturnValue(usage.promise);
  transport.head.mockResolvedValueOnce(
    json({
      object: 'cma.agent.event_head',
      schema_version: 1,
      agent_id: agentId,
      incarnation,
      through_cursor: cursor(0),
      active_turn: null,
    }),
  );
  transport.snapshot.mockResolvedValueOnce(json(page([item(1, firstTurn, binding)], 1)));
  const view = mount();
  try {
    await waitFor(() => expect(readUsage).toHaveBeenCalledOnce());
    await waitFor(() => expect(stop()).toBeEnabled());
    await waitFor(() => expect(transport.streaming).toBe(true));
    await act(async () => {
      // A stream that starts at the head also brings the start of the turn.
      transport.durable(1, firstTurn, binding);
      transport.durable(2, { type: 'turn_completed', turn_sequence: 1 });
    });
    expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();

    await act(async () => usage.resolve(AGENT_USAGE));
    await screen.findByRole('button', { name: 'Context usage: 40%' });
    expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();
  } finally {
    view.unmount();
    usage.resolve(AGENT_USAGE);
  }
});

it('recovers the original Stop after a lost acknowledgement while the reply stays active', async () => {
  const { transport, mount } = openFirstReply();
  transport.snapshot.mockResolvedValueOnce(json(page([item(1, firstTurn, binding)], 1)));
  transport.control.mockRejectedValueOnce(new TypeError('lost control receipt'));
  mount();
  await waitFor(() => expect(stop()).toBeEnabled());
  fireEvent.click(stop());
  const recover = await screen.findByRole('button', { name: 'Try stopping again' });
  expect(stop()).toBeDisabled();
  expect(stop()).toHaveAccessibleDescription('The reply is still running.');
  escape();
  expect(transport.control).toHaveBeenCalledOnce();
  fireEvent.click(recover);
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Stopping response' })).toBeDisabled(),
  );
  expect(transport.control).toHaveBeenCalledTimes(2);
  const [originalTarget, original] = transport.control.mock.calls[0]!;
  const [replayedTarget, replayed] = transport.control.mock.calls[1]!;
  expect(replayedTarget).toBe(originalTarget);
  expect(replayed?.body).toBe(original?.body);
  expect(new Headers(replayed?.headers).get('idempotency-key')).toBe(
    new Headers(original?.headers).get('idempotency-key'),
  );
});

it.each([
  [
    'legacy unbound',
    null,
    undefined,
    'Stop is unavailable because this turn has no bound response.',
  ],
  [
    'unsupported',
    binding,
    json({
      ...observation(),
      runtime_support: { cancel: false, steer: true, resolve_approval: true },
    }),
    'This Agent’s runtime does not support stopping this response.',
  ],
  [
    'denied',
    binding,
    json(
      { error: { type: 'permission_error', code: 'forbidden', message: 'Denied', param: null } },
      403,
    ),
    'Only the owner can stop this response.',
  ],
  [
    'inactive',
    binding,
    json({ ...observation(), target_active: false }),
    'This response is no longer active.',
  ],
] as const)(
  'explains why Stop is unavailable for a %s first reply',
  async (_, target, availability, reason) => {
    const { transport, mount } = openFirstReply();
    transport.snapshot.mockResolvedValueOnce(json(page([item(1, firstTurn, target)], 1)));
    if (availability) transport.observe.mockResolvedValueOnce(availability);
    mount();
    await waitFor(() => expect(stop()).toHaveAccessibleDescription(reason));
    expect(stop()).toBeDisabled();
    escape();
    expect(transport.control).not.toHaveBeenCalled();
  },
);
