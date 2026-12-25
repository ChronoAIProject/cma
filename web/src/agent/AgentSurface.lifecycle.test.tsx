import { mockConnectedAccount } from '../test/connectedAccounts';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import type { SandboxDetail } from '../api/types';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import { olderProtocol } from './olderProtocol.fixture';

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('keeps the Sandbox status neutral until its own lifecycle read resolves', async () => {
  vi.useFakeTimers();
  let resolveSandbox: (sandbox: SandboxDetail) => void = () => {};
  const readSandbox = vi
    .fn()
    .mockImplementationOnce(
      () => new Promise<SandboxDetail>((resolve) => (resolveSandbox = resolve)),
    )
    .mockResolvedValue({ ...sandboxFixture('retired'), revision: 4 });
  const client = agentClient({
    ...olderProtocol(),
    readAgent: async () => ({
      ...AGENT_DETAIL,
      sandbox: { ...AGENT_DETAIL.sandbox, status: 'retired' },
    }),
    readSandbox,
  });
  function ObservedAgent() {
    const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
    return <AgentSurface agentId="agt_1" controller={controller} onNavigate={vi.fn()} />;
  }
  render(
    <CmaClientProvider client={client}>
      <ObservedAgent />
    </CmaClientProvider>,
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  const sandbox = screen.getByRole('link', { name: 'Sandbox' });
  expect(screen.queryByText('Sandbox · Deleted')).not.toBeInTheDocument();
  await act(async () => resolveSandbox(sandboxFixture()));
  expect(screen.getByRole('link', { name: 'Sandbox · Running' })).toBe(sandbox);
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(readSandbox).toHaveBeenCalledTimes(2);
  expect(screen.queryByText('Sandbox · Deleted')).not.toBeInTheDocument();
});

it('submits exactly once during a slow successful Sandbox refresh without losing the draft', async () => {
  vi.useFakeTimers();
  const readSandbox = vi.fn(async () => sandboxFixture());
  const runAgent = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({ ...olderProtocol(), readSandbox, runAgent });
  function ObservedAgent() {
    const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
    return (
      <AgentSurface
        agentId="agt_1"
        controller={controller}

        onNavigate={vi.fn()}
      />
    );
  }
  render(
    <CmaClientProvider client={client}>
      <ObservedAgent />
    </CmaClientProvider>,
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  readSandbox.mockImplementation(
    () =>
      new Promise((resolve) => {
        setTimeout(() => resolve(sandboxFixture()), 7000);
      }),
  );
  const draft = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(draft, { target: { value: 'Send while refreshing' } });
  // Start the settled-idle read and keep it pending while submitting.
  await act(() => vi.advanceTimersByTimeAsync(65_500));
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  expect(draft).toHaveValue('Send while refreshing');
  expect(
    screen.queryByText('Sandbox status is unavailable. Reconnecting.'),
  ).not.toBeInTheDocument();
  await act(async () => {
    fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
  });
  expect(runAgent).not.toHaveBeenCalled();
  await act(() => vi.advanceTimersByTimeAsync(1500));
  expect(runAgent).toHaveBeenCalledOnce();
  await act(() => vi.advanceTimersByTimeAsync(1500));
  expect(runAgent).toHaveBeenCalledOnce();
});

it('keeps the Sandbox badge and draft steady through one missed poll', async () => {
  vi.useFakeTimers();
  mockConnectedAccount('alice');
  const own = (): SandboxDetail => ({ ...sandboxFixture(), owner: 'alice' });
  const readSandbox = vi.fn(async () => own());
  const runAgent = vi.fn();
  const client = agentClient({ ...olderProtocol(), readSandbox, runAgent });
  function ObservedAgent({ suspended }: { readonly suspended: boolean }) {
    const controller = useAgentController(client, 'agt_1', { suspended, viewerId: 'alice' });
    return (
      <AgentSurface agentId="agt_1" viewerId="alice" controller={controller} onNavigate={vi.fn()} />
    );
  }
  const view = (suspended: boolean) => (
    <CmaClientProvider client={client}>
      <ObservedAgent suspended={suspended} />
    </CmaClientProvider>
  );
  const { rerender } = render(view(false));
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  await advance(0);
  const draft = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(draft, { target: { value: 'Keep this draft' } });
  const send = screen.getByRole('button', { name: 'Send message' });
  const sandbox = screen.getByRole('link', { name: 'Sandbox · Running' });
  readSandbox.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
  await advance(60_000);
  expect(send).toBeEnabled();
  expect(sandbox).toHaveAccessibleName('Sandbox · Running');
  expect(screen.queryByText('Draft only')).not.toBeInTheDocument();
  expect(draft).toHaveValue('Keep this draft');

  readSandbox.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
  await advance(5000);
  expect(send).toBeDisabled();
  expect(sandbox).toHaveAccessibleName('Sandbox');
  expect(screen.getByText('Draft only')).toBeVisible();
  expect(draft).toHaveValue('Keep this draft');

  await advance(5000);
  expect(send).toBeEnabled();
  let rejectRefresh: (reason: Error) => void = () => {};
  readSandbox.mockImplementationOnce(
    () =>
      new Promise<SandboxDetail>((_resolve, reject) => {
        rejectRefresh = reject;
      }),
  );
  await advance(60_000);
  expect(readSandbox).toHaveBeenCalledTimes(5);
  rerender(view(true));
  await act(async () => rejectRefresh(new ApiError(503, 'Unavailable')));
  expect(send).toBeDisabled();
  expect(screen.getByText('Draft only')).toBeVisible();
  expect(draft).toHaveValue('Keep this draft');
  expect(runAgent).not.toHaveBeenCalled();
});

it('retains usage and drafts across lifecycle changes without polling machine resources from the conversation', async () => {
  vi.useFakeTimers();
  let sandbox: SandboxDetail = { ...sandboxFixture('paused'), runtimeVersion: undefined };
  let acceptInitial: (value: SandboxDetail) => void = () => {};
  const readSandbox = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<SandboxDetail>((resolve) => {
          acceptInitial = resolve;
        }),
    )
    .mockImplementation(async () => sandbox);
  const readAgentResources = vi.fn(async () => {
    if (sandbox.status !== 'active') throw new ApiError(422, 'No runtime');
    return {
      agent_id: 'agt_1',
      sandbox_id: 'sbx_1',
      uptime_ms: 10000,
      cpu_usage_usec: 1000000,
      cpu_millis_limit: 4000,
      memory_bytes_used: 1024 ** 3,
      memory_bytes_limit: 8 * 1024 ** 3,
      memory_bytes_peak: null,
      stall_permille: null,
      ceiling_hits: null,
      allocation_failures: null,
      kills: null,
      received_bytes: 2048,
      sent_bytes: 1024,
    };
  });
  const runAgent = vi.fn();
  const client = agentClient({ ...olderProtocol(), readSandbox, readAgentResources, runAgent });
  function ObservedAgent() {
    const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
    return (
      <AgentSurface
        agentId="agt_1"
        controller={controller}

        onNavigate={vi.fn()}
      />
    );
  }
  render(
    <CmaClientProvider client={client}>
      <ObservedAgent />
    </CmaClientProvider>,
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(readSandbox).toHaveBeenCalledOnce();
  expect(readAgentResources).not.toHaveBeenCalled();
  await act(async () => acceptInitial(sandbox));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(readSandbox).toHaveBeenCalledTimes(2);
  expect(readAgentResources).not.toHaveBeenCalled();
  expect(screen.queryByLabelText('Sandbox resources')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: /^Context usage:/ })).toBeVisible();
  expect(screen.getByRole('button', { name: /^Context usage:/ })).toHaveAccessibleDescription(
    /Agent total.*120 input · 60 output/,
  );
  expect(document.querySelector('.context-ring')).toBeNull();
  const draft = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(draft, { target: { value: 'Preserve this draft' } });
  expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
  sandbox = sandboxFixture('active');
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(readAgentResources).not.toHaveBeenCalled();
  expect(screen.queryByLabelText('Sandbox resources')).not.toBeInTheDocument();
  expect(draft).toHaveValue('Preserve this draft');
  expect(screen.getAllByText('The repository is ready.')).toHaveLength(1);
  expect(runAgent).not.toHaveBeenCalled();
});

it.each(['minimum', 'maximum', 'changing'] as const)(
  'holds Send and Enter across lifecycle observations with %s jitter',
  async (jitter) => {
    vi.useFakeTimers();
    const random = vi.spyOn(Math, 'random').mockReturnValue(jitter === 'minimum' ? 0 : 0.999);
    if (jitter === 'changing')
      random.mockReturnValueOnce(0).mockReturnValueOnce(0).mockReturnValueOnce(0);
    let sandbox: SandboxDetail = sandboxFixture();
    let unavailable = false;
    const runAgent = vi.fn().mockResolvedValue(undefined);
    const readSandbox = vi.fn(async () => {
      if (unavailable) throw new Error('read unavailable');
      return sandbox;
    });
    const client = agentClient({ ...olderProtocol(), readSandbox, runAgent });
    const observeNext = async (interval: number) => {
      const previous = readSandbox.mock.calls.length;
      await act(() => vi.advanceTimersByTimeAsync(interval));
      expect(readSandbox.mock.calls.length).toBeGreaterThan(previous);
    };
    function ObservedAgent() {
      const controller = useAgentController(client, 'agt_1', { viewerId: 'alice' });
      return (
        <AgentSurface
          agentId="agt_1"
          controller={controller}

          onNavigate={vi.fn()}
        />
      );
    }
    render(
      <CmaClientProvider client={client}>
        <ObservedAgent />
      </CmaClientProvider>,
    );
    await act(() => vi.advanceTimersByTimeAsync(0));
    const draft = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(draft, { target: { value: 'Keep this unsubmitted draft' } });
    expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();

    for (const [status, opKind, phase, label] of [
      ['pausing', 'pause_sandbox', 'executing', 'Pausing'],
      ['pausing', 'pause_sandbox', 'fencing_rollback', 'Pausing'],
      ['reviving', 'revive_sandbox', 'executing', 'Resuming'],
      ['rotating', 'update_sandbox_image', 'executing', 'Updating environment'],
    ] as const) {
      // Exercise unchanged observations up to the maximum backoff before the
      // next phase. Assertions wait for its completed read within the bound.
      await act(() => vi.advanceTimersByTimeAsync(15000));
      sandbox = {
        ...sandboxFixture(status),
        lifecycle: {
          ...sandboxFixture(status).lifecycle!,
          operation: { opId: opKind, opKind, phase },
          result:
            status === 'reviving'
              ? {
                  state: 'in_progress',
                  operationId: opKind,
                  startedAt: '2026-09-08T00:00:00Z',
                  continuing: true,
                  actions: ['observe'],
                }
              : undefined,
          interruption:
            status === 'reviving'
              ? {
                  cause: 'out_of_memory',
                  detectedAt: '2026-09-08T00:00:00Z',
                  memoryLimitMib: 8192,
                }
              : undefined,
        },
      };
      await observeNext(status === 'pausing' && phase === 'executing' ? 45_000 : 15_000);
      expect(draft).toBeEnabled();
      expect(draft).toHaveValue('Keep this unsubmitted draft');
      expect(draft).toHaveAccessibleDescription(new RegExp(label));
      expect(screen.queryByRole('region', { name: 'Sandbox progress' })).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
      fireEvent.keyDown(draft, { key: 'Enter' });
      fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
      expect(runAgent).not.toHaveBeenCalled();
      expect(screen.getAllByText('The repository is ready.')).toHaveLength(1);
      if (status === 'reviving') {
        expect(screen.getByRole('region', { name: 'Sandbox recovery' })).toHaveTextContent(
          'Recovering your sandbox',
        );
        expect(screen.getByText(/ran out of memory. Configured memory: 8 GiB/)).toBeInTheDocument();
        expect(screen.getByText('Operation in progress')).toBeInTheDocument();
      }
    }

    unavailable = true;
    await observeNext(15_000);
    expect(draft).toHaveAccessibleDescription(/Reconnecting/);
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
    await observeNext(5000);
    expect(draft).toHaveAccessibleDescription(/Reconnecting/);
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled();
    expect(draft).toHaveValue('Keep this unsubmitted draft');
    unavailable = false;
    sandbox = sandboxFixture('paused');
    await observeNext(5000);
    expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled();
    expect(draft).toHaveValue('Keep this unsubmitted draft');
    expect(runAgent).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.submit(screen.getByRole('form', { name: 'Message Agent' }));
    });
    expect(runAgent).toHaveBeenCalledOnce();
  },
);
