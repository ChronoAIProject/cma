import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { sandboxLifecycleRead } from '../data/resourceAccess';
import { createReadRuntime } from '../data/readRuntime';
import { readOnce } from '../data/readScheduler';
import { renderWithQueryClient } from '../test/query';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { invalidateToasts, setToastScope } from '../state/toasts';
import { ToastRegion } from '../ui/ToastRegion';
import { SandboxActionObservation } from './useSandboxActionObservation';
import type { SandboxActionRequest } from './sandboxActionRequest';

const scope = {
  viewerId: 'owner',
  authEpoch: 0,
  resource: 'agent-manager:sandbox:sbx_1',
  stateRevision: 'intent',
};
const request: SandboxActionRequest = {
  action: { kind: 'pause_sandbox', sandboxId: 'sbx_1' },
  key: 'intent',
  phase: 'accepted',
  scope,
};
const tick = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
beforeEach(() => {
  vi.useFakeTimers();
  setToastScope(scope);
});
afterEach(() => {
  invalidateToasts({});
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each(['pause_sandbox', 'revive_sandbox'] as const)(
  'settles %s only on exact terminal detail without a pending operation',
  async (kind) => {
    const resume = kind === 'revive_sandbox';
    const target = sandboxFixture(resume ? 'active' : 'paused');
    let sandbox = sandboxFixture(resume ? 'reviving' : 'pausing');
    const readSandbox = vi.fn(async () => sandbox);
    const onSettled = vi.fn();
    const props = {
      client: agentClient({ readSandbox }),
      request: { ...request, action: { kind, sandboxId: 'sbx_1' } },
      onSettled,
      enabled: true,
    };
    const view = render(
      <>
        <SandboxActionObservation {...props} request={{ ...props.request, phase: 'submitting' }} />
        <ToastRegion />
      </>,
    );
    await tick();
    expect(readSandbox).not.toHaveBeenCalled();
    view.rerender(
      <>
        <SandboxActionObservation {...props} />
        <ToastRegion />
      </>,
    );
    await tick();
    expect(screen.getByRole('status')).toHaveTextContent('request accepted');
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss notification' }));
    sandbox = {
      ...target,
      lifecycle: {
        ...target.lifecycle!,
        operation: { opId: 'operation', opKind: kind, phase: 'executing' },
      },
    };
    await tick(2000);
    expect(onSettled).not.toHaveBeenCalled();
    expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
    sandbox = target;
    await tick(2000);
    expect(onSettled).toHaveBeenCalledExactlyOnceWith(true);
    expect(screen.getByRole('status')).toHaveTextContent(
      resume ? 'Sandbox resumed.' : 'Sandbox paused.',
    );
    await tick(60_000);
    expect(readSandbox).toHaveBeenCalledTimes(3);
  },
);

it('preserves a longer retry floor and stops after refusal', async () => {
  const readSandbox = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'synthetic raw failure', undefined, undefined, 12000))
    .mockRejectedValueOnce(new ApiError(403, 'synthetic raw denial'));
  const onSettled = vi.fn();
  render(
    <>
      <SandboxActionObservation
        client={agentClient({ readSandbox })}
        request={request}
        enabled
        onSettled={onSettled}
        onNavigate={vi.fn()}
      />
      <ToastRegion />
    </>,
  );
  await tick();
  expect(screen.getByRole('status')).toHaveTextContent(
    'We couldn’t confirm whether the Sandbox paused',
  );
  expect(screen.queryByText(/synthetic raw/)).not.toBeInTheDocument();
  await tick(11999);
  expect(readSandbox).toHaveBeenCalledTimes(1);
  await tick(1);
  expect(onSettled).toHaveBeenCalledExactlyOnceWith(false);
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  await tick(60_000);
  expect(readSandbox).toHaveBeenCalledTimes(2);
});

it('cannot republish after a superseding scope withdraws the old operation', async () => {
  let resolve!: (value: ReturnType<typeof sandboxFixture>) => void;
  const readSandbox = vi.fn(
    () =>
      new Promise<ReturnType<typeof sandboxFixture>>((done) => {
        resolve = done;
      }),
  );
  render(
    <>
      <SandboxActionObservation
        client={agentClient({ readSandbox })}
        request={request}
        enabled
        onSettled={vi.fn()}
      />
      <ToastRegion />
    </>,
  );
  await tick();
  act(() => setToastScope({ ...scope, stateRevision: 'superseded' }));
  await act(async () => resolve(sandboxFixture('paused')));
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
});

it.each([0, 60_000])(
  'requires a fresh read for a hidden receipt after a %i ms clock rollback',
  async (rollback) => {
    const runtime = createReadRuntime();
    const sandbox = sandboxFixture('paused');
    const readSandbox = vi.fn(async () => sandbox);
    const client = agentClient({ readSandbox });
    await readOnce(
      runtime,
      sandboxLifecycleRead({
        client,
        sandboxId: sandbox.id,
        viewer: scope.viewerId,
        epoch: scope.authEpoch,
        enabled: true,
      }),
    );
    vi.setSystemTime(Date.now() - rollback);
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    const settled = vi.fn();
    renderWithQueryClient(
      <SandboxActionObservation client={client} request={request} enabled onSettled={settled} />,
      { queryClient: runtime.queryClient },
    );
    fireEvent(document, new Event('visibilitychange', { bubbles: true }));
    await tick();
    expect(readSandbox).toHaveBeenCalledTimes(1);
    expect(settled).not.toHaveBeenCalled();
    await tick(1);
    hidden.mockReturnValue(false);
    fireEvent(document, new Event('visibilitychange', { bubbles: true }));
    await tick();
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(settled).toHaveBeenCalledExactlyOnceWith(true);
  },
);

it('requires a Sandbox read started after acceptance even when an older request is in flight', async () => {
  const runtime = createReadRuntime();
  const paused = sandboxFixture('paused');
  let finish!: (sandbox: typeof paused) => void;
  const readSandbox = vi
    .fn<() => Promise<typeof paused>>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(sandboxFixture('pausing'));
  const client = agentClient({ readSandbox });
  const beforeReceipt = readOnce(
    runtime,
    sandboxLifecycleRead({
      client,
      sandboxId: paused.id,
      viewer: scope.viewerId,
      epoch: scope.authEpoch,
      enabled: true,
    }),
  );
  await tick();

  const settled = vi.fn();
  renderWithQueryClient(
    <SandboxActionObservation client={client} request={request} enabled onSettled={settled} />,
    { queryClient: runtime.queryClient },
  );
  await act(async () => {
    finish(paused);
    await beforeReceipt;
  });
  await tick();
  expect(readSandbox).toHaveBeenCalledTimes(2);
  expect(settled).not.toHaveBeenCalled();
});
