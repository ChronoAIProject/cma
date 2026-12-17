import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { sandboxLifecycle } from '../api-client/instances/lifecycle.js';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import type { SandboxDetail } from '../api/types';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { PUBLIC_RECORD, publicClient } from '../test/public';
import { Progress } from '../public/Progress';
import { LifecycleProgress, elapsedDuration } from './LifecycleProgress';
import { LaunchSandboxProgress } from './LaunchSandboxProgress';

const start = '2026-09-08T09:27:18Z';
const observation = '2026-09-08T09:30:18Z';
const restoring = (phase: 'executing' | 'fencing_rollback' = 'executing'): SandboxDetail => ({
  ...sandboxFixture('reviving'),
  lifecycle: {
    pause: { allowed: false },
    revive: { allowed: false },
    operation: { opId: 'revive-original', opKind: 'revive_sandbox', phase },
    result: {
      operationId: 'revive-original',
      state: 'in_progress',
      startedAt: start,
      continuing: true,
      actions: ['observe'],
    },
  },
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('shows server stages and a ticking elapsed time without inventing file transfers', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(observation);
  render(<LifecycleProgress sandbox={restoring()} observedAt={observation} />);
  expect(screen.getByText('Elapsed: 3m 0s')).toBeInTheDocument();
  expect(
    screen.getByText('The Sandbox is carrying out the recorded operation.'),
  ).toBeInTheDocument();
  expect(screen.queryByText(/Downloading|unpacking|S3/)).not.toBeInTheDocument();
  expect(screen.getByText(/Last checked/).querySelector('time')).toHaveAttribute(
    'datetime',
    observation,
  );
  fireEvent.click(screen.getByText('Activity details'));
  expect(screen.queryByText('Done')).not.toBeInTheDocument();
  expect(screen.getAllByText('In progress')).toHaveLength(1);
  expect(screen.queryByText('Waiting')).not.toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(600_000));
  expect(screen.getByText('Elapsed: 13m 0s')).toBeInTheDocument();
  expect(screen.queryByText('Done')).not.toBeInTheDocument();
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
});

it('uses the recorded start across remounts and clears preparation after activation', () => {
  vi.useFakeTimers();
  vi.setSystemTime(observation);
  const first = render(<LifecycleProgress sandbox={restoring()} />);
  first.unmount();
  const second = render(<LifecycleProgress sandbox={restoring('fencing_rollback')} />);
  expect(screen.getByText('Elapsed: 3m 0s')).toBeInTheDocument();
  expect(screen.getAllByText('Recovering environment')[0]).toBeInTheDocument();
  expect(screen.queryByText('Done')).not.toBeInTheDocument();
  second.rerender(<LifecycleProgress sandbox={sandboxFixture()} />);
  expect(screen.queryByRole('region', { name: 'Sandbox progress' })).not.toBeInTheDocument();
  expect(vi.getTimerCount()).toBe(0);
});

it('does not leak unknown phases or infer completed stages from an unknown phase', async () => {
  expect(() =>
    sandboxLifecycle({
      pause: { allowed: false },
      revive: { allowed: false },
      operation: {
        op_id: 'revive-original',
        op_kind: 'revive_sandbox',
        phase: 'unrecognized_wire_phase',
      },
    }),
  ).toThrow();
  render(<LifecycleProgress sandbox={restoring()} stale />);
  expect(screen.getByText('Operation in progress')).toBeInTheDocument();
  expect(screen.queryByText('unrecognized_wire_phase')).not.toBeInTheDocument();
  expect(screen.queryByText('Done')).not.toBeInTheDocument();
  expect(screen.getByText(/Status updates interrupted/)).toHaveAttribute('role', 'status');
  await act(async () => {});
});

it.each([
  ['pausing', 'pause_sandbox', 'Pausing environment'],
  ['provisioning', undefined, 'Starting'],
  ['reviving', 'revive_sandbox', 'Resuming environment'],
] as const)('describes background progress accurately when %s', async (status, opKind, label) => {
  const sandbox = sandboxFixture(status);
  render(
    <LifecycleProgress
      sandbox={{
        ...sandbox,
        lifecycle: {
          pause: { allowed: false },
          revive: { allowed: false },
          operation: opKind ? { opId: 'op-test', opKind, phase: 'executing' } : undefined,
        },
      }}
    />,
  );
  await act(async () => {});
  expect(screen.getAllByText(label)[0]).toBeVisible();
  const background = screen.queryByText('This continues if you leave this page.');
  if (opKind) expect(background).toBeVisible();
  else expect(background).not.toBeInTheDocument();
  expect(
    screen.queryByText('Preparation continues if you close this page.'),
  ).not.toBeInTheDocument();
});

it('shows rollback without falsely completing the normal pause stages', async () => {
  const sandbox = restoring();
  render(
    <LifecycleProgress
      sandbox={{
        ...sandbox,
        status: 'pausing',
        lifecycle: {
          ...sandbox.lifecycle!,
          operation: { opId: 'pause-original', opKind: 'pause_sandbox', phase: 'fencing_rollback' },
          result: { ...sandbox.lifecycle!.result!, operationId: 'pause-original' },
        },
      }}
    />,
  );
  expect(screen.getAllByText('Recovering environment')[0]).toBeInTheDocument();
  expect(screen.getByText(/returning to a safe state/)).toBeInTheDocument();
  expect(screen.queryByText('Done')).not.toBeInTheDocument();
  expect(screen.getAllByText('In progress')).toHaveLength(1);
  await act(async () => {});
});

it('formats elapsed time without negative, invalid or wrapped-hour values', () => {
  expect(elapsedDuration('invalid', Date.now())).toBeUndefined();
  expect(elapsedDuration(start, Date.parse(start) - 5000)).toBe('0m 0s');
  expect(elapsedDuration(start, Date.parse(start) + 3_665_000)).toBe('1h 1m 5s');
});

it('retains the last stage during an outage, recovers and aborts on unmount', async () => {
  vi.useFakeTimers();
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce(restoring())
    .mockRejectedValueOnce(new Error('private diagnostic must not be displayed'))
    .mockResolvedValue(restoring('fencing_rollback'));
  const client = agentClient({ readSandbox });
  const view = render(
    <CmaClientProvider client={client}>
      <LaunchSandboxProgress sandboxId="sbx_1" />
    </CmaClientProvider>,
  );
  await act(async () => {});
  await act(() => vi.advanceTimersByTimeAsync(1500));
  expect(within(view.container).getByText(/Status updates interrupted/)).toHaveAttribute(
    'role',
    'status',
  );
  expect(screen.getByText('Last confirmed stage')).toBeInTheDocument();
  expect(screen.queryByText(/private diagnostic/)).not.toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(
    screen.queryByText(/Status updates interrupted/, { selector: ':not([aria-hidden="true"])' }),
  ).not.toBeInTheDocument();
  expect(within(view.container).getByText('Recovering environment')).toBeVisible();
  expect(screen.queryByText('Done')).not.toBeInTheDocument();
  const signal = readSandbox.mock.calls.at(-1)?.[1].signal as AbortSignal;
  const reads = readSandbox.mock.calls.length;
  view.unmount();
  expect(signal.aborted).toBe(true);
  // React Aria restores focus and checks for detached transitions over two frames.
  await act(() => vi.advanceTimersByTimeAsync(32));
  expect(vi.getTimerCount()).toBe(0);
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  expect(readSandbox).toHaveBeenCalledTimes(reads);
});

it.each([401, 403, 404])('clears last progress after HTTP %i', async (status) => {
  vi.useFakeTimers();
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce(restoring())
    .mockRejectedValue(new ApiError(status, 'Not available'));
  render(
    <CmaClientProvider client={agentClient({ readSandbox })}>
      <LaunchSandboxProgress sandboxId="sbx_1" />
    </CmaClientProvider>,
  );
  await act(async () => {});
  await act(() => vi.advanceTimersByTimeAsync(1500));
  expect(screen.queryByRole('region', { name: 'Sandbox progress' })).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent('Sandbox progress is unavailable');
});

it('never overlaps reads, skips hidden pages and rejects another sandbox', async () => {
  vi.useFakeTimers();
  let resolve: (value: SandboxDetail) => void = () => {};
  const readSandbox = vi.fn(
    () =>
      new Promise<SandboxDetail>((done) => {
        resolve = done;
      }),
  );
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  render(
    <CmaClientProvider client={agentClient({ readSandbox })}>
      <LaunchSandboxProgress sandboxId="sbx_1" />
    </CmaClientProvider>,
  );
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  fireEvent(document, new Event('visibilitychange'));
  expect(readSandbox).toHaveBeenCalledTimes(1);
  await act(async () => resolve(restoring()));
  hidden.mockReturnValue(true);
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  expect(readSandbox).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(false);
  fireEvent(document, new Event('visibilitychange'));
  expect(readSandbox).toHaveBeenCalledTimes(2);
  await act(async () => resolve({ ...restoring(), id: 'sbx_wrong' }));
  expect(screen.queryByRole('region', { name: 'Sandbox progress' })).not.toBeInTheDocument();
});

it('shows sandbox progress inside the preparing row of the actual Launch journey', async () => {
  const client = publicClient();
  vi.mocked(client.requests.read).mockResolvedValue({
    ...PUBLIC_RECORD,
    state: 'sandbox_pending',
    blocked_reason: { type: 'sandbox_paused_reviving' },
    resolution: { ...PUBLIC_RECORD.resolution, sandbox: { state: 'reused', id: 'sbx_1' } },
  });
  render(
    <CmaClientProvider client={agentClient({ readSandbox: async () => restoring() })}>
      <Progress client={client} id={PUBLIC_RECORD.id} onNavigate={vi.fn()} />
    </CmaClientProvider>,
  );
  const row = (await screen.findByRole('heading', { name: 'Sandbox' })).closest('li')!;
  const details = await within(row).findByRole('button', { name: 'Activity details' });
  expect(within(row).getByText(/Elapsed:/)).toBeVisible();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  fireEvent.click(details);
  const dialog = await screen.findByRole('dialog', { name: 'Sandbox progress' });
  const region = within(dialog).getByRole('region', { name: 'Sandbox progress' });
  expect(
    within(region).getByText('The Sandbox is carrying out the recorded operation.'),
  ).toBeInTheDocument();
  expect(client.requests.start).not.toHaveBeenCalled();
});
