import { act, cleanup, fireEvent, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { renderWithQueryClient } from '../test/query';
import { ConnectionWizard } from './ConnectionWizard';
import { ConnectionFailure, type ConnectionClient } from './client';

const session = vi.hoisted(() => ({
  subject: 'synthetic-owner' as string | undefined,
  signal: undefined as AbortSignal | undefined,
}));
vi.mock('../auth/identity', () => ({
  useAuthenticatedSubject: () => session.subject,
  useIdentityUncertain: () => false,
  useSessionReadSignal: () => session.signal,
}));
vi.mock('./ConnectionWizardContent', async () => {
  const { ConnectionWizardView } = await import('./ConnectionWizardView');
  return { ConnectionWizardContent: ConnectionWizardView };
});

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date', 'performance'] });
  vi.stubEnv('VITE_CONNECTION_INTENT_RECOVERY_ENABLED', 'false');
  session.subject = 'synthetic-owner';
  session.signal = new AbortController().signal;
});
afterEach(() => {
  cleanup();
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.unstubAllEnvs();
});

const flush = () => act(async () => {});
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

function fixture() {
  const check = vi
    .fn<ConnectionClient['check']>()
    .mockRejectedValueOnce(new ConnectionFailure(503, 'identity_unavailable', 90_000));
  const client: ConnectionClient = { check, start: vi.fn(), cancel: vi.fn() };
  const onReady = vi.fn();
  const report = (owner = session.subject!) => ({
    owner,
    ready: true,
    checked_at: '2026-12-04T00:00:00Z',
    services: [],
  });
  const view = (epoch = 4, ready = true) => (
    <QueryAuthorityEpoch value={epoch}>
      <QueryIdentityReady value={ready}>
        <ConnectionWizard
          target={{ type: 'agent', id: 'synthetic-agent' }}
          client={client}
          onReady={onReady}
        />
      </QueryIdentityReady>
    </QueryAuthorityEpoch>
  );
  return { check, onReady, report, view };
}

it.each(['owner', 'epoch'])(
  'clears the old retry floor when the authenticated %s changes',
  async (change) => {
    const { check, onReady, report, view } = fixture();
    const mounted = renderWithQueryClient(view());
    await flush();
    expect(screen.getByText(/Retrying in 90 seconds/)).toBeVisible();
    await advance(1000);
    mounted.rerender(view());
    await flush();
    expect(check).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/Retrying in 89 seconds/)).toBeVisible();
    if (change === 'owner') session.subject = 'synthetic-next-owner';
    session.signal = new AbortController().signal;
    const nextReport = report();
    check.mockResolvedValue(nextReport);
    mounted.rerender(view(change === 'epoch' ? 5 : 4));
    await flush();
    expect(check).toHaveBeenCalledTimes(2);
    expect(onReady).toHaveBeenCalledExactlyOnceWith(nextReport);
    expect(screen.queryByText(/Retrying in/)).not.toBeInTheDocument();
    await advance(90_000);
    expect(check).toHaveBeenCalledTimes(2);
  },
);

it('keeps the deadline across an identity pause and manual retry', async () => {
  const { check, onReady, report, view } = fixture();
  const mounted = renderWithQueryClient(view());
  await flush();
  mounted.rerender(view(4, false));
  await advance(4000);
  fireEvent.click(screen.getByRole('button', { name: 'Verify again' }));
  await flush();
  mounted.rerender(view());
  await flush();
  expect(check).toHaveBeenCalledTimes(1);
  check.mockResolvedValue(report());
  await advance(85_999);
  expect(check).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(check).toHaveBeenCalledTimes(2);
  expect(onReady).toHaveBeenCalledExactlyOnceWith(report());
});

it('does not send the scheduled retry into an ended session', async () => {
  const controller = new AbortController();
  session.signal = controller.signal;
  const { check, onReady, view } = fixture();
  renderWithQueryClient(view());
  await flush();
  act(() => controller.abort());
  await advance(94_000);
  expect(check).toHaveBeenCalledTimes(1);
  expect(onReady).not.toHaveBeenCalled();
});

it('ignores an old owner failure that arrives after the owner changes', async () => {
  const { check, onReady, report, view } = fixture();
  let reject!: (cause: unknown) => void;
  check.mockReset().mockReturnValueOnce(new Promise((_, fail) => (reject = fail)));
  const mounted = renderWithQueryClient(view());
  await flush();
  const signal = check.mock.calls[0]?.[2];
  session.subject = 'synthetic-next-owner';
  session.signal = new AbortController().signal;
  check.mockResolvedValue(report());
  mounted.rerender(view(5));
  await flush();
  expect(signal?.aborted).toBe(true);
  await act(async () => reject(new ConnectionFailure(503, 'identity_unavailable', 90_000)));
  expect(onReady).toHaveBeenCalledExactlyOnceWith(report());
  expect(screen.queryByText(/Retrying in/)).not.toBeInTheDocument();
  await advance(90_000);
  expect(check).toHaveBeenCalledTimes(2);
});
