import { SandboxFundingContext } from './data/sandboxStanding';
import { fundingState } from './test/sandboxFunding';
import { coalesceDetailReads } from './api/detailReads';
import { deferred } from './data/testing/deferred.test-support';
import { ToastRegion } from './ui/ToastRegion';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useDeletionNoticeReconciliation } from './useDeletionNoticeReconciliation';
import { useResourceActions } from './ResourceActions';
import { agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';
import type { CmaWebClient } from './api/client';
import { connectionClient, type ConnectionReport } from './connections/client';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function Actions({
  client,
  viewerId = 'owner',
  changed = vi.fn(),
}: {
  readonly client: CmaWebClient;
  readonly viewerId?: string;
  readonly changed?: (target: import('./agent/resourceChange').ResourceChange) => void;
}) {
  const actions = useResourceActions(client, changed, undefined, viewerId);
  return (
    <>
      {['first', 'second'].map((id) => (
        <button
          key={id}
          disabled={actions.pending || actions.busySandboxIds.has(id)}
          onClick={() => actions.select({ kind: 'pause_sandbox', sandboxId: id })}
        >
          Pause {id}
        </button>
      ))}
      <button
        disabled={actions.pending || actions.busySandboxIds.has('first')}
        onClick={() => actions.select({ kind: 'revive_sandbox', sandboxId: 'first' })}
      >
        Resume first
      </button>
      {actions.notice}
      <ToastRegion />
      {actions.error === undefined ? null : <p role="alert">{actions.error}</p>}
      {actions.overlay}
    </>
  );
}

it('observes concurrent accepted requests separately and releases each target only after confirmation', async () => {
  vi.useFakeTimers();
  const states = new Map([
    ['first', 'pausing'],
    ['second', 'pausing'],
  ]);
  const pauseSandbox = vi.fn().mockResolvedValue(undefined);
  const readSandbox = vi.fn(async (id: string) => ({
    ...sandboxFixture(states.get(id) === 'paused' ? 'paused' : 'pausing'),
    id,
  }));
  render(<Actions client={agentClient({ pauseSandbox, readSandbox })} />);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(screen.getByRole('button', { name: 'Pause first' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Pause second' })).toBeEnabled();
  expect(screen.getByRole('status')).toHaveTextContent('Pause request accepted.');
  expect(screen.queryByText('Sandbox paused.')).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss notification' }));
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause second' })));
  expect(pauseSandbox.mock.calls.map(([id]) => id)).toEqual(['first', 'second']);
  expect(screen.getByRole('button', { name: 'Pause second' })).toBeDisabled();
  states.set('first', 'paused');
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.getByRole('button', { name: 'Pause first' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Pause second' })).toBeDisabled();
  expect(screen.getByRole('status')).toHaveTextContent('Sandbox paused.');
  states.set('second', 'paused');
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(screen.getByRole('button', { name: 'Pause second' })).toBeEnabled();
  expect(screen.getByRole('status')).toHaveTextContent('Sandbox paused.');
  expect(pauseSandbox).toHaveBeenCalledTimes(2);
});

function readyConnections(owner = 'owner'): ConnectionReport {
  return {
    owner,
    ready: true,
    checked_at: '2026-10-15T00:00:00Z',
    services: [],
  };
}

it('checks resume connections silently and releases unrelated controls after acceptance', async () => {
  let finish!: (report: ConnectionReport) => void;
  const check = vi.spyOn(connectionClient, 'check').mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const reviveSandbox = vi.fn().mockResolvedValue(undefined);
  render(
    <Actions
      client={agentClient({
        reviveSandbox,
        readSandbox: async (id) => ({ ...sandboxFixture('reviving'), id }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  expect(check).toHaveBeenCalledWith(
    { type: 'sandbox', id: 'first' },
    undefined,
    expect.any(AbortSignal),
  );
  expect(reviveSandbox).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  await act(async () => finish(readyConnections()));
  expect(reviveSandbox).toHaveBeenCalledOnce();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent('Resume request accepted.');
  expect(screen.getByRole('button', { name: 'Resume first' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Pause second' })).toBeEnabled();
  expect(screen.queryByText('Sandbox resumed.')).not.toBeInTheDocument();
});

it('opens connection assistance only for a missing required connection', async () => {
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: false,
    checked_at: '2026-10-15T00:00:00Z',
    services: [
      {
        service: 'github',
        display_name: 'GitHub',
        kind: 'nyxid',
        state: 'missing',
        connection_mode: 'hosted',
      },
    ],
  });
  const reviveSandbox = vi.fn().mockResolvedValue(undefined);
  render(<Actions client={agentClient({ reviveSandbox })} />);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  expect(await screen.findByRole('dialog', { name: 'Connect your accounts' })).toBeVisible();
  expect(reviveSandbox).not.toHaveBeenCalled();
});

it.each(['unavailable', 'changed owner'] as const)(
  'keeps Resume held and exposes a failed connection check: %s',
  async (failure) => {
    const check = vi.spyOn(connectionClient, 'check');
    if (failure === 'unavailable') check.mockRejectedValue(new Error('Connections unavailable.'));
    else check.mockResolvedValue(readyConnections('another-owner'));
    const reviveSandbox = vi.fn();
    render(<Actions client={agentClient({ reviveSandbox })} />);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
    expect(reviveSandbox).not.toHaveBeenCalled();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(
      screen
        .getAllByRole('alert')
        .some((item) =>
          item.textContent?.includes(
            failure === 'unavailable' ? 'Connections unavailable.' : 'Your CMA account changed.',
          ),
        ),
    ).toBe(true);
    expect(screen.getByRole('button', { name: 'Resume first' })).toBeEnabled();
  },
);

it('cancels a pending connection check when the viewer changes', async () => {
  let finish!: (report: ConnectionReport) => void;
  const check = vi.spyOn(connectionClient, 'check').mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const reviveSandbox = vi.fn();
  const client = agentClient({ reviveSandbox });
  const view = render(<Actions client={client} />);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  view.rerender(<Actions client={client} viewerId="another-owner" />);
  expect(check.mock.calls[0]![2]?.aborted).toBe(true);
  await act(async () => finish(readyConnections()));
  expect(reviveSandbox).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
});

it('reports the latest action error and clears connection errors when another action succeeds', async () => {
  vi.spyOn(connectionClient, 'check').mockRejectedValue(new Error('Connections unavailable.'));
  const pauseSandbox = vi.fn().mockRejectedValueOnce(new Error('Pause outcome unknown.'));
  pauseSandbox.mockResolvedValueOnce(undefined);
  const reviveSandbox = vi.fn();
  render(
    <Actions
      client={agentClient({
        pauseSandbox,
        reviveSandbox,
        readSandbox: async (id) => ({ ...sandboxFixture('pausing'), id }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(screen.getByRole('status')).toHaveTextContent('We couldn’t confirm the pause request');
  expect(screen.queryByText('Pause outcome unknown.')).not.toBeInTheDocument();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  expect(
    screen.getAllByRole('alert').some((item) => item.textContent === 'Connections unavailable.'),
  ).toBe(true);
  expect(reviveSandbox).not.toHaveBeenCalled();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(screen.getByRole('alert')).toBeEmptyDOMElement();
  expect(pauseSandbox.mock.calls[1]).toEqual(pauseSandbox.mock.calls[0]);
});

it('keeps an uncertain Pause visible and retains its key for explicit recovery', async () => {
  const pauseSandbox = vi.fn().mockRejectedValueOnce(new Error('Outcome unknown.'));
  pauseSandbox.mockResolvedValueOnce(undefined);
  render(
    <Actions
      client={agentClient({
        pauseSandbox,
        readSandbox: async (id) => ({ ...sandboxFixture('pausing'), id }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(screen.getByRole('status')).toHaveTextContent('We couldn’t confirm the pause request');
  expect(screen.queryByText('Operation progress')).not.toBeInTheDocument();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(pauseSandbox).toHaveBeenCalledTimes(2);
  expect(pauseSandbox.mock.calls[1]).toEqual(pauseSandbox.mock.calls[0]);
  expect(screen.getByRole('status')).toHaveTextContent('Pause request accepted.');
});

it('surfaces an eventual failure even after accepted status was dismissed', async () => {
  vi.useFakeTimers();
  let failed = false;
  const pauseSandbox = vi.fn().mockResolvedValue(undefined);
  render(
    <Actions
      client={agentClient({
        pauseSandbox,
        readSandbox: async (id) => ({
          ...sandboxFixture(failed ? 'failed' : 'pausing'),
          id,
        }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss notification' }));
  failed = true;
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.getByRole('alert')).toHaveTextContent(
    'The Sandbox couldn’t finish pausing. Open Sandbox details to check what happened.',
  );
  expect(screen.getByRole('alert')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Pause first' })).toBeEnabled();
  expect(pauseSandbox).toHaveBeenCalledOnce();
});

it.each(['pause', 'resume'] as const)(
  'releases an accepted %s when a runtime update has settled and needs retry',
  async (action) => {
    vi.useFakeTimers();
    vi.spyOn(connectionClient, 'check').mockResolvedValue(readyConnections());
    let failed = false;
    const command = vi.fn().mockResolvedValue(undefined);
    render(
      <Actions
        client={agentClient({
          pauseSandbox: command,
          reviveSandbox: command,
          readSandbox: async (id) => {
            const status =
              action === 'pause' ? (failed ? 'active' : 'pausing') : failed ? 'paused' : 'reviving';
            const sandbox = sandboxFixture(status);
            return {
              ...sandbox,
              id,
              lifecycle: failed
                ? {
                    ...sandbox.lifecycle!,
                    result: {
                      state: 'failed',
                      code: 'runtime_update_parked',
                      operationId: 'update-operation',
                      startedAt: sandbox.updatedAt,
                      continuing: false,
                      actions: ['observe', 'retire'],
                    },
                  }
                : sandbox.lifecycle,
              runtimeUpdate: failed
                ? {
                    currentVersion: 'registry.example/runtime:old',
                    latestVersion: 'registry.example/runtime:new',
                    targetVersion: 'registry.example/runtime:new',
                    updateAvailable: true,
                    state: 'failed',
                    canUpdate: true,
                    preservesHome: true,
                    startedAt: sandbox.updatedAt,
                  }
                : undefined,
            };
          },
        })}
      />,
    );
    const control = screen.getByRole('button', {
      name: action === 'pause' ? 'Pause first' : 'Resume first',
    });
    await act(async () => fireEvent.click(control));
    expect(control).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss notification' }));
    failed = true;
    await act(() => vi.advanceTimersByTimeAsync(2000));
    expect(control).toBeEnabled();
    expect(screen.getByRole('alert')).toHaveTextContent(
      'The Sandbox update needs attention. Open Sandbox details to try the update again.',
    );
    expect(screen.queryByText(`Sandbox ${action === 'pause' ? 'paused' : 'resumed'}.`)).toBeNull();
    expect(command).toHaveBeenCalledOnce();
  },
);

it.each(['pause_sandbox', 'revive_sandbox'] as const)(
  'releases %s after a later confirmed rollback even when the transition was missed',
  async (kind) => {
    vi.useFakeTimers();
    vi.spyOn(connectionClient, 'check').mockResolvedValue(readyConnections());
    const resume = kind === 'revive_sandbox';
    const command = vi.fn().mockResolvedValueOnce(6).mockResolvedValueOnce(9);
    const original = { ...sandboxFixture(resume ? 'paused' : 'active'), id: 'first' };
    const restored = { ...original, revision: 8 };
    const readSandbox = vi
      .fn()
      .mockResolvedValueOnce({
        ...sandboxFixture(resume ? 'active' : 'paused'),
        id: 'first',
        revision: 4,
      })
      .mockResolvedValueOnce(original)
      .mockResolvedValueOnce({ ...original, revision: 6 })
      .mockResolvedValueOnce({
        ...original,
        revision: 7,
        lifecycle: {
          ...original.lifecycle!,
          operation: { opId: 'operation', opKind: kind, phase: 'fencing_rollback' },
        },
      })
      .mockResolvedValueOnce({
        ...original,
        revision: 7,
        lifecycle: {
          ...original.lifecycle!,
          result: { state: 'recoverable_pending', continuing: true, actions: ['observe'] },
        },
      })
      .mockResolvedValueOnce(restored)
      .mockResolvedValue({
        ...sandboxFixture(resume ? 'active' : 'paused'),
        id: 'first',
        revision: 10,
      });
    render(
      <Actions
        client={agentClient({ pauseSandbox: command, reviveSandbox: command, readSandbox })}
      />,
    );
    const control = screen.getByRole('button', { name: resume ? 'Resume first' : 'Pause first' });
    await act(async () => fireEvent.click(control));
    for (let reads = 1; reads <= 5; reads++) {
      expect(readSandbox).toHaveBeenCalledTimes(reads);
      expect(control).toBeDisabled();
      await act(() => vi.advanceTimersByTimeAsync(2000));
    }
    expect(control).toBeEnabled();
    expect(screen.getByRole('alert')).toHaveTextContent(
      resume
        ? 'Sandbox is still paused. Try resuming again.'
        : 'Sandbox is still running. Try pausing again.',
    );
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(readSandbox).toHaveBeenCalledTimes(6);
    expect(command).toHaveBeenCalledOnce();
    await act(async () => fireEvent.click(control));
    expect(command).toHaveBeenCalledTimes(2);
    expect(command.mock.calls[1]![1].idempotencyKey).not.toBe(
      command.mock.calls[0]![1].idempotencyKey,
    );
    expect(screen.getByRole('status')).toHaveTextContent(
      resume ? 'Sandbox resumed.' : 'Sandbox paused.',
    );
  },
);

it('surfaces failed background observations without unlocking or replaying the request', async () => {
  vi.useFakeTimers();
  const pauseSandbox = vi.fn().mockResolvedValue(undefined);
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce({ ...sandboxFixture('pausing'), id: 'first' })
    .mockRejectedValueOnce(new Error('Read unavailable.'))
    .mockResolvedValue({ ...sandboxFixture('pausing'), id: 'first' });
  render(<Actions client={agentClient({ pauseSandbox, readSandbox })} />);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss notification' }));
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.getByRole('status')).toHaveTextContent(
    'We couldn’t confirm whether the Sandbox paused',
  );
  expect(screen.getByRole('button', { name: 'Pause first' })).toBeDisabled();
  await act(() => vi.advanceTimersByTimeAsync(5001));
  expect(readSandbox).toHaveBeenCalledTimes(3);
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Pause first' })).toBeDisabled();
  expect(pauseSandbox).toHaveBeenCalledOnce();
});

it('notifies the exact target on acceptance and completion, but not a failed command', async () => {
  vi.useFakeTimers();
  const changed = vi.fn();
  const pauseSandbox = vi
    .fn()
    .mockRejectedValueOnce(new Error('Not accepted'))
    .mockResolvedValue(undefined);
  let status: 'active' | 'paused' = 'active';
  render(
    <Actions
      changed={changed}
      client={agentClient({
        pauseSandbox,
        readSandbox: async (id) => ({ ...sandboxFixture(status), id }),
      })}
    />,
  );
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(changed).not.toHaveBeenCalled();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Pause first' })));
  expect(changed).toHaveBeenCalledExactlyOnceWith({ kind: 'pause_sandbox', sandboxId: 'first' });
  status = 'paused';
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(changed.mock.calls).toEqual([
    [{ kind: 'pause_sandbox', sandboxId: 'first' }],
    [{ kind: 'pause_sandbox', sandboxId: 'first' }],
  ]);
});

it.each(['Pause', 'Resume'] as const)(
  'shares one fresh read after %s acceptance and ignores the late pre-action detail',
  async (label) => {
    vi.spyOn(connectionClient, 'check').mockResolvedValue(readyConnections());
    const old = deferred<ReturnType<typeof sandboxFixture>>();
    const fresh = deferred<ReturnType<typeof sandboxFixture>>();
    const sibling = deferred<ReturnType<typeof sandboxFixture>>();
    const accept = deferred<number>();
    const readTarget = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
    const readSandbox = vi.fn((id: string) => (id === 'first' ? readTarget() : sibling.promise));
    const scope = coalesceDetailReads(
      agentClient({
        readSandbox,
        pauseSandbox: () => accept.promise,
        reviveSandbox: () => accept.promise,
      }),
    );
    render(<Actions client={scope.client} />);
    const before = scope.client.readSandbox('first').catch((reason: unknown) => reason);
    const otherPage = scope.client.readSandbox('second');
    await act(async () => fireEvent.click(screen.getByRole('button', { name: label + ' first' })));
    expect(readTarget).toHaveBeenCalledOnce();
    await act(async () => accept.resolve(sandboxFixture().revision));
    expect(readTarget).toHaveBeenCalledTimes(2);
    expect(await before).toMatchObject({ name: 'AbortError' });
    const page = scope.client.readSandbox('first');
    const navigation = scope.client.readSandbox('first');
    const otherNavigation = scope.client.readSandbox('second');
    const prior = { ...sandboxFixture(label === 'Pause' ? 'active' : 'paused'), id: 'first' };
    const terminal = { ...sandboxFixture(label === 'Pause' ? 'paused' : 'active'), id: 'first' };
    await act(async () => old.resolve(prior));
    expect(screen.getByRole('status')).toHaveTextContent('request accepted');
    await act(async () => fresh.resolve(terminal));
    expect(await Promise.all([page, navigation])).toEqual([terminal, terminal]);
    expect(screen.getByRole('status')).toHaveTextContent(
      label === 'Pause' ? 'Sandbox paused.' : 'Sandbox resumed.',
    );
    sibling.resolve({ ...sandboxFixture(), id: 'second' });
    await Promise.all([otherPage, otherNavigation]);
    expect(readSandbox.mock.calls.map(([id]) => id)).toEqual(['first', 'second', 'first']);
    scope.dispose();
  },
);

it.each(['viewer', 'epoch'] as const)(
  'keeps pending detail and a late Pause receipt within their original %s',
  async (boundary) => {
    const accept = deferred<number>();
    const old = deferred<ReturnType<typeof sandboxFixture>>();
    const fresh = deferred<ReturnType<typeof sandboxFixture>>();
    const readSandbox = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
    const source = agentClient({ readSandbox, pauseSandbox: () => accept.promise });
    const view = renderHook(
      ({ viewer, epoch }) => {
        const { client } = useDeletionNoticeReconciliation(source, viewer, epoch, true);
        const actions = useResourceActions(
          client,
          vi.fn(),
          undefined,
          viewer,
          undefined,
          true,
          undefined,
          undefined,
          undefined,
          epoch,
        );
        return { client, actions };
      },
      { initialProps: { viewer: 'first-owner', epoch: 1 } },
    );
    const before = view.result.current.client
      .readSandbox('sandbox')
      .catch((reason: unknown) => reason);
    act(() => view.result.current.actions.select({ kind: 'pause_sandbox', sandboxId: 'sandbox' }));
    view.rerender({
      viewer: boundary === 'viewer' ? 'next-owner' : 'first-owner',
      epoch: boundary === 'epoch' ? 2 : 1,
    });
    const after = view.result.current.client.readSandbox('sandbox');
    expect(readSandbox).toHaveBeenCalledTimes(2);
    await act(async () => accept.resolve(sandboxFixture('pausing').revision));
    const sibling = view.result.current.client.readSandbox('sandbox');
    expect(readSandbox).toHaveBeenCalledTimes(2);
    old.resolve({ ...sandboxFixture('active'), id: 'sandbox' });
    await before;
    const next = { ...sandboxFixture('paused'), id: 'sandbox' };
    fresh.resolve(next);
    expect(await Promise.all([after, sibling])).toEqual([next, next]);
  },
);

it('rechecks spending after a delayed Resume connection check', async () => {
  const report = deferred<ConnectionReport>();
  vi.spyOn(connectionClient, 'check').mockReturnValue(report.promise);
  const reviveSandbox = vi.fn().mockResolvedValue(undefined);
  const client = agentClient({ reviveSandbox });
  const view = (kind: 'eligible' | 'restricted') => (
    <SandboxFundingContext value={fundingState(kind)}>
      <Actions client={client} />
    </SandboxFundingContext>
  );
  const { rerender } = render(view('eligible'));
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Resume first' })));
  rerender(view('restricted'));
  await act(async () => report.resolve(readyConnections()));
  expect(reviveSandbox).not.toHaveBeenCalled();
});
