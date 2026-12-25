import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { connectionClient } from '../connections/client';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import { useAgentDraft } from './draft';
import { accessRequests } from './accessRequests';
import { olderProtocol } from './olderProtocol.fixture';
import { binding, cursor, harness, incarnation, json, page } from './transport/controller.fixture';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it('preserves the same draft and uploaded attachment while opening and closing the model dialog and sends them unchanged', async () => {
  const user = userEvent.setup();
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: '2026-11-03T10:00:00Z',
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  const runAgent = vi.fn().mockResolvedValue(undefined);
  const models = vi.fn().mockResolvedValue([{ id: 'gpt-6', label: 'GPT-6', available: true }]);
  const upload = vi.fn().mockResolvedValue({
    id: 'att_notes',
    agentId: 'agt_1',
    name: 'notes.txt',
    path: '/home/attachments/agt_1/att_notes/notes.txt',
    size: 5,
    mediaType: 'text/plain',
    sha256: 'a'.repeat(64),
  });
  const client = agentClient({
    ...olderProtocol(),
    readAgentSettings: async () => ({
      model: 'gpt-6',
      reasoning_effort: 'high',
      permission_mode: 'autonomous',
    }),
    readAgentModels: models,
    updateAgentSettings: vi.fn(),
    uploadAgentAttachment: upload,
    runAgent,
  });
  function Agent() {
    const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
    return (
      <CmaClientProvider client={client}>
        <AgentSurface
          agentId="agt_1"
          viewerId="alice"
          lifecycleClient={client}
          controller={controller}

          onNavigate={() => undefined}
        />
      </CmaClientProvider>
    );
  }
  render(<Agent />);
  const field = await screen.findByRole('textbox', { name: 'Message' });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Attach files' })).toBeEnabled());
  fireEvent.change(field, { target: { value: 'Keep this draft\nand its attachment.' } });
  fireEvent.drop(field, {
    dataTransfer: { files: [new File(['notes'], 'notes.txt', { type: 'text/plain' })] },
  });
  const attachments = await screen.findByRole('list', { name: 'Attachments' });
  expect(await within(attachments).findByText('Ready')).toBeVisible();
  const chip = await screen.findByRole('button', { name: /^Model and reasoning effort:/ });
  expect(chip).toHaveTextContent('gpt-6 High');
  expect(models).not.toHaveBeenCalled();
  expect(chip).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('button', { name: /^Agent settings:/ })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Agent settings' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Permission mode' })).toBeEnabled();
  await user.click(chip);
  expect(await screen.findByRole('radio', { name: 'GPT-6', checked: true })).toBeVisible();
  expect(models).toHaveBeenCalledOnce();
  expect(chip).toHaveTextContent('GPT-6 High');
  await user.keyboard('{Escape}');
  expect(chip).toHaveAttribute('aria-expanded', 'false');
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(field);
  expect(field).toHaveValue('Keep this draft\nand its attachment.');
  expect(screen.getByText('notes.txt')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Send message' }));
  await waitFor(() => expect(runAgent).toHaveBeenCalledOnce());
  expect(runAgent.mock.calls[0]![0].messages).toEqual([
    {
      role: 'user',
      content:
        'Keep this draft\nand its attachment.\n\nAttached files are available in the sandbox. Read the relevant files at these paths; images can be opened with your image tool:\n' +
        '[\n  {\n    "name": "notes.txt",\n    "path": "/home/attachments/agt_1/att_notes/notes.txt",\n    "media_type": "text/plain",\n    "size_bytes": 5\n  }\n]',
    },
  ]);
  expect(upload).toHaveBeenCalledOnce();
  expect(client.updateAgentSettings).not.toHaveBeenCalled();
});

const modelUpdateOutcomes = [
  'confirm',
  'reject',
  'leave',
  'wrong model',
  'wrong effort',
  'late',
  'pending',
  'stale read',
  'superseded model',
  'superseded effort',
  'queue confirm',
  'queue reject',
  'effort confirm',
  'effort reject',
];
it.each([
  ...modelUpdateOutcomes.map((result) => ({ result, loadingHistory: false })),
  { result: 'confirm', loadingHistory: true },
  { result: 'reject', loadingHistory: true },
  { result: 'confirm', loadingHistory: 'live idle head' },
  { result: 'reject', loadingHistory: 'live idle head' },
])(
  'orders an immediate send behind the model update ($result, history loading: $loadingHistory)',
  async ({ result, loadingHistory }) => {
    const user = userEvent.setup();
    vi.spyOn(connectionClient, 'check').mockResolvedValue({
      owner: 'alice',
      ready: true,
      checked_at: '2026-11-03T10:00:00Z',
      services: [],
    });
    vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
    const transport = harness();
    let finishHistory!: () => void;
    const live = loadingHistory === 'live idle head';
    if (live) {
      transport.head.mockResolvedValueOnce(
        json({
          object: 'cma.agent.event_head',
          schema_version: 1,
          agent_id: 'agt_1',
          incarnation,
          through_cursor: cursor(0),
          active_turn: null,
        }),
      );
    }
    if (loadingHistory) {
      vi.spyOn(transport.client, 'readSandbox').mockResolvedValue({
        ...sandboxFixture(),
        owner: 'alice',
      });
      transport.snapshot.mockReturnValueOnce(
        new Promise((resolve) => {
          finishHistory = () => resolve(json(page([], 0)));
        }),
      );
    }
    const settings = {
      model: 'first',
      reasoning_effort: 'high',
      permission_mode: 'guarded',
    } as const;
    const effort = result.startsWith('effort');
    const next = effort
      ? { ...settings, reasoning_effort: 'medium' as const }
      : { ...settings, model: 'second' };
    const queued = result.startsWith('queue');
    const superseded = result.startsWith('superseded');
    const recheck = superseded || result === 'stale read';
    let checks = 0;
    let finish!: () => void;
    const update = vi.fn().mockImplementation(
      () =>
        new Promise((resolve, reject) => {
          finish = () => {
            if (result.endsWith('reject')) return reject(new Error('Lost reply'));
            if (result === 'wrong model') return resolve(settings);
            if (result === 'wrong effort') return resolve({ ...next, reasoning_effort: 'low' });
            resolve({ ...next, pending: result === 'pending' || recheck });
          };
        }),
    );
    const client = {
      ...transport.client,
      readAgentSettings: async () => {
        if (!update.mock.calls.length) return settings;
        if (result === 'leave') return next;
        checks++;
        if (result === 'stale read' && checks > 1) return { ...next, pending: false };
        if (result === 'pending') return { ...next, pending: true };
        if (result === 'superseded effort')
          return { ...next, reasoning_effort: 'low' as const, pending: false };
        return { ...settings, pending: false };
      },
      readAgentModels: async () => [{ id: 'second', label: 'Second', available: true }],
      updateAgentSettings: update,
    };
    function Agent() {
      const draft = useAgentDraft(client, 'alice', 'agt_1');
      const controller = useAgentController(client, 'agt_1', {
        viewerId: 'alice',
        authorizedLineage: loadingHistory
          ? {
              agentId: AGENT_DETAIL.id,
              workspaceId: AGENT_DETAIL.workspace.id,
              sandboxId: AGENT_DETAIL.sandbox.id,
            }
          : undefined,
      });
      return (
        <CmaClientProvider client={client}>
          <AgentSurface
            agentId="agt_1"
            viewerId="alice"
            draft={draft}
            controller={controller}
            onNavigate={() => undefined}
          />
        </CmaClientProvider>
      );
    }
    const view = render(<Agent />);
    if (!loadingHistory) await waitFor(() => expect(transport.streaming).toBe(true));
    const field = await screen.findByRole('textbox', { name: 'Message' });
    fireEvent.change(field, { target: { value: 'Use my selected model' } });
    // Until the settings are confirmed the message stays where it was written.
    const expectHeld = () => {
      expect(field).toHaveValue('Use my selected model');
      expect(
        screen.queryByText('Use my selected model', { selector: ':not(textarea)' }),
      ).toBeNull();
      expect(screen.getByRole('button', { name: /^(Send|Queue) message$/ })).toHaveAttribute(
        'aria-busy',
        'true',
      );
      expect(transport.post).not.toHaveBeenCalled();
    };
    await user.click(await screen.findByRole('button', { name: /^Model and reasoning effort:/ }));
    if (effort) {
      const slider = await screen.findByRole('slider', { name: 'Reasoning effort' });
      slider.focus();
      await user.keyboard('{ArrowLeft}');
      expect(slider).toHaveAttribute('aria-valuetext', 'Medium');
    } else await user.click(await screen.findByRole('radio', { name: 'Second' }));
    await user.keyboard('{Escape}');
    if (loadingHistory) {
      const send = screen.getByRole('button', { name: 'Send message' });
      await waitFor(() => expect(send).toBeEnabled());
      await user.click(send);
      if (!live) expect(update).not.toHaveBeenCalled();
      expectHeld();
      if (!live) {
        await act(async () => finishHistory());
        await waitFor(() => expect(transport.streaming).toBe(true));
      }
    }
    await waitFor(() =>
      expect(update).toHaveBeenCalledExactlyOnceWith('agt_1', next, expect.any(Object)),
    );
    if (result === 'late' || result === 'pending' || recheck)
      vi.useFakeTimers({ shouldAdvanceTime: true });
    if (queued) {
      await act(async () =>
        transport.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding),
      );
    }
    const sendLabel = queued ? 'Queue message' : 'Send message';
    if (!loadingHistory) await user.click(screen.getByRole('button', { name: sendLabel }));
    expectHeld();
    fireEvent.keyDown(field, { key: 'Enter' });
    expectHeld();
    if (result === 'late' || result === 'pending') {
      if (result === 'pending') await act(async () => finish());
      await act(async () => vi.advanceTimersByTimeAsync(15000));
      expect(field).toHaveValue('Use my selected model');
      expect(
        screen.queryByText('Use my selected model', { selector: ':not(textarea)' }),
      ).toBeNull();
      expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
      expect(screen.getByRole('alert')).toHaveTextContent('Your message was not sent');
      expect(screen.queryByText(/Waiting for .*settings/i)).toBeNull();
      expect(screen.getByRole('button', { name: 'Refresh current settings' })).toHaveAttribute(
        'title',
        'Refresh current settings',
      );
      if (result === 'late') await act(async () => finish());
      expect(transport.post).not.toHaveBeenCalled();
      return;
    }
    if (result === 'leave') view.unmount();
    await act(async () => finish());
    if (recheck) {
      await act(async () => vi.advanceTimersByTimeAsync(500));
      expect(checks).toBe(1);
      expect(transport.post).not.toHaveBeenCalled();
      await act(async () => vi.advanceTimersByTimeAsync(2000));
      expect(checks).toBe(2);
      if (!superseded) {
        await waitFor(() => expect(transport.post).toHaveBeenCalledOnce());
        return;
      }
    }
    if (superseded) {
      const retry = await screen.findByRole('button', { name: 'Retry settings update' });
      expect(retry).toBeEnabled();
      expect(field).toHaveValue('Use my selected model');
      expect(
        screen.queryByText('Use my selected model', { selector: ':not(textarea)' }),
      ).toBeNull();
      expect(transport.post).not.toHaveBeenCalled();
      expect(update).toHaveBeenCalledOnce();
      update.mockResolvedValueOnce(next);
      await user.click(retry);
      await waitFor(() => expect(update).toHaveBeenCalledTimes(2));
      expect(update.mock.calls[1]![2].idempotencyKey).not.toBe(
        update.mock.calls[0]![2].idempotencyKey,
      );
      expect(transport.post).not.toHaveBeenCalled();
      await user.click(screen.getByRole('button', { name: 'Send message' }));
      await waitFor(() => expect(transport.post).toHaveBeenCalledOnce());
      return;
    }
    if (result.endsWith('confirm')) {
      await waitFor(() => expect(transport.post).toHaveBeenCalledOnce());
      expect(JSON.parse(String(transport.post.mock.calls[0]![0]?.body)).input).toBe(
        'Use my selected model',
      );
    } else if (result === 'leave') {
      render(<Agent />);
      const restored = await screen.findByRole('textbox', { name: 'Message' });
      await waitFor(() => expect(restored).toHaveValue('Use my selected model'));
      expect(
        screen.queryByText('Use my selected model', { selector: ':not(textarea)' }),
      ).toBeNull();
      const send = screen.getByRole('button', { name: sendLabel });
      await waitFor(() => expect(send).toBeEnabled());
      expect(transport.post).not.toHaveBeenCalled();
      await user.click(send);
      expect(restored).toHaveValue('Use my selected model');
      expect(transport.post).not.toHaveBeenCalled();
      expect(update).toHaveBeenCalledOnce();
      update.mockResolvedValueOnce(next);
      await user.click(screen.getByRole('button', { name: 'Retry settings update' }));
      await waitFor(() => expect(update).toHaveBeenCalledTimes(2));
      expect(update.mock.calls[1]![2].idempotencyKey).toBe(update.mock.calls[0]![2].idempotencyKey);
      expect(update.mock.calls[1]![1]).toEqual(next);
      expect(transport.post).not.toHaveBeenCalled();
      await user.click(screen.getByRole('button', { name: sendLabel }));
      await waitFor(() => expect(transport.post).toHaveBeenCalledOnce());
      expect(JSON.parse(String(transport.post.mock.calls[0]![0]?.body)).input).toBe(
        'Use my selected model',
      );
    } else {
      expect(await screen.findByRole('alert')).toHaveTextContent(/confirm/i);
      expect(screen.queryByText(/This update is not yet confirmed/)).toBeNull();
      if (!queued)
        expect(screen.getByRole('button', { name: 'Retry settings update' })).toBeEnabled();
      await waitFor(() => expect(field).toHaveValue('Use my selected model'));
      expect(
        screen.queryByText('Use my selected model', { selector: ':not(textarea)' }),
      ).toBeNull();
      await user.click(screen.getByRole('button', { name: sendLabel }));
      await waitFor(() => expect(field).toHaveValue('Use my selected model'));
      expect(update).toHaveBeenCalledOnce();
      expect(transport.post).not.toHaveBeenCalled();
    }
    if (live) {
      await act(async () => finishHistory());
      await waitFor(() => expect(transport.streaming).toBe(true));
      expect(update).toHaveBeenCalledOnce();
      expect(transport.post).toHaveBeenCalledTimes(result === 'confirm' ? 1 : 0);
    }
  },
);

it('keeps Responses selected after applying compact settings and describes queue and interruption accurately', async () => {
  const user = userEvent.setup();
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: '2026-11-03T10:00:00Z',
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  const transport = harness();
  const settings = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  } as const;
  const update = vi.fn().mockResolvedValue({ ...settings, permission_mode: 'guarded' });
  const client = {
    ...transport.client,
    readAgentSettings: async () => settings,
    readAgentModels: async () => [{ id: 'gpt-6', label: 'GPT-6', available: true }],
    updateAgentSettings: update,
  };
  function Agent() {
    const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
    return (
      <CmaClientProvider client={client}>
        <AgentSurface
          agentId="agt_1"
          viewerId="alice"
          controller={controller}

          onNavigate={() => undefined}
        />
      </CmaClientProvider>
    );
  }
  render(<Agent />);
  await waitFor(() => expect(transport.streaming).toBe(true));
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Next message stays on Responses' } });
  await user.click(await screen.findByRole('button', { name: 'Permission mode' }));
  await user.click(screen.getByRole('menuitemradio', { name: 'Guarded' }));
  await user.click(screen.getByRole('button', { name: 'Apply settings' }));
  await screen.findByText('Settings applied to this Agent.');
  expect(update).toHaveBeenCalledWith(
    'agt_1',
    { ...settings, permission_mode: 'guarded' },
    expect.any(Object),
  );
  await act(async () => transport.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  await user.click(screen.getByRole('button', { name: 'Steering mode: Queue' }));
  expect(screen.getByText('Process after the current turn finishes.')).toBeVisible();
  expect(
    screen.getByText('Stop the current turn, then start a new turn with this message.'),
  ).toBeVisible();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('button', { name: 'Stop response' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Queue message' }));
  await waitFor(() => expect(transport.post).toHaveBeenCalledOnce());
  expect(JSON.parse(String(transport.post.mock.calls[0]![0]?.body)).input).toBe(
    'Next message stays on Responses',
  );
  expect(transport.client.runAgent).not.toHaveBeenCalled();
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(field);
});
