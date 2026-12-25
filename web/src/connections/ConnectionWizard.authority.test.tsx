import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import * as readiness from '../data/connections/readiness';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { renderHookWithQueryClient, renderWithQueryClient } from '../test/query';
import { ConnectionWizard } from './ConnectionWizard';
import type { ConnectionClient } from './client';
import { OtherAccount } from './otherAccount';
import { useConnectionGate } from './useConnectionGate';

const session = vi.hoisted(() => ({
  subject: 'viewer-a' as string | undefined,
  signal: undefined as AbortSignal | undefined,
}));
vi.mock('../auth/identity', () => ({
  useAuthenticatedSubject: () => session.subject,
  useIdentityUncertain: () => false,
  useSessionReadSignal: () => session.signal,
}));

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
  session.subject = 'viewer-a';
  session.signal = undefined;
});

it('checks a replacement client after the previous wizard completed', async () => {
  vi.stubEnv('VITE_CONNECTION_INTENT_RECOVERY_ENABLED', 'true');
  function client(ready: boolean): ConnectionClient {
    return {
      check: vi.fn<ConnectionClient['check']>().mockResolvedValue({
        owner: 'viewer-a',
        ready,
        checked_at: '',
        services: [],
      }),
      start: vi.fn(),
      cancel: vi.fn(),
    };
  }
  const onReady = vi.fn();
  const target = { type: 'sandbox', id: 'sandbox' } as const;
  const wizard = (api: ConnectionClient) => (
    <ConnectionWizard
      target={target}
      client={api}
      onReady={onReady}
      passive
      presentation="dialog"
    />
  );
  const first = client(true);
  const replacement = client(false);
  const view = renderWithQueryClient(wizard(first));
  await waitFor(() => expect(onReady).toHaveBeenCalledOnce());
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  view.rerender(wizard(replacement));
  expect(await screen.findByRole('dialog')).toBeVisible();
  expect(first.check).toHaveBeenCalledOnce();
  expect(replacement.check).toHaveBeenCalledExactlyOnceWith(
    target,
    undefined,
    expect.any(AbortSignal),
  );
  expect(onReady).toHaveBeenCalledOnce();
});

it('only opens a passive wizard once verification confirms a connection is needed', async () => {
  vi.useFakeTimers();
  vi.stubEnv('VITE_CONNECTION_INTENT_RECOVERY_ENABLED', 'true');
  const check = vi
    .fn<ConnectionClient['check']>()
    .mockRejectedValueOnce(new Error('First check failed'))
    .mockResolvedValueOnce({
      owner: 'viewer-a',
      ready: false,
      checked_at: '',
      services: [],
    })
    .mockRejectedValueOnce(new Error('Another check failed'))
    .mockImplementation(() => new Promise(() => {}));
  const client = { check, start: vi.fn(), cancel: vi.fn() };
  const wizard = (api: ConnectionClient) => (
    <>
      <button autoFocus>Keep focus</button>
      <ConnectionWizard
        target={{ type: 'sandbox', id: 'sandbox' }}
        client={api}
        presentation="dialog"
        passive
        onReady={vi.fn()}
      />
    </>
  );
  const view = renderWithQueryClient(wizard(client));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(check).toHaveBeenCalledOnce();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Keep focus' })).toHaveFocus();
  await act(() => vi.advanceTimersByTimeAsync(4000));
  expect(screen.getByRole('dialog')).toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(2000));
  vi.useRealTimers();
  const retry = await screen.findByRole('button', { name: 'Verify again' });
  fireEvent.click(retry);
  await waitFor(() => expect(check).toHaveBeenCalledTimes(4));
  expect(screen.getByRole('dialog')).toBeInTheDocument();
  const nextCheck = vi.fn<ConnectionClient['check']>(() => new Promise(() => {}));
  view.rerender(wizard({ ...client, check: nextCheck }));
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
});

it('gives fixed feedback when access ends during an explicit connection check', async () => {
  const authority = new AbortController();
  session.signal = authority.signal;
  const check = vi
    .spyOn(readiness, 'readConnectionReadiness')
    .mockImplementation(() => new Promise(() => {}));
  const submit = vi.fn();
  const cancelled = vi.fn();
  const hook = renderHookWithQueryClient(() => useConnectionGate());
  let completion!: Promise<void>;
  act(() => {
    completion = hook.result.current.checkAndRun(
      { type: 'agent', id: 'agent' },
      'viewer-a',
      submit,
      undefined,
      cancelled,
    );
  });
  await waitFor(() => expect(check).toHaveBeenCalledOnce());
  expect(hook.result.current.pending).toBe(true);
  await act(async () => {
    authority.abort();
    await completion;
  });
  expect(submit).not.toHaveBeenCalled();
  expect(cancelled).toHaveBeenCalledOnce();
  expect(hook.result.current.pending).toBe(false);
  expect(hook.result.current.error).toBe(
    'The connections could not be verified. Please try sending again.',
  );
});

it('waits for verified identity and scopes a personal wizard check', async () => {
  vi.useFakeTimers();
  const original = new AbortController();
  session.signal = original.signal;
  let finish!: (report: Awaited<ReturnType<ConnectionClient['check']>>) => void;
  const check = vi
    .fn<ConnectionClient['check']>(() => new Promise(() => {}))
    .mockReturnValueOnce(new Promise((resolve) => (finish = resolve)));
  const client = { check, start: vi.fn(), cancel: vi.fn() };
  const onReady = vi.fn();
  function view(ready: boolean, epoch = 4) {
    return (
      <QueryAuthorityEpoch value={epoch}>
        <QueryIdentityReady value={ready}>
          <ConnectionWizard
            target={{ type: 'agent', id: 'agent' }}
            client={client}
            onReady={onReady}
          />
        </QueryIdentityReady>
      </QueryAuthorityEpoch>
    );
  }
  const mounted = renderWithQueryClient(view(false));
  await act(async () => {});
  expect(check).not.toHaveBeenCalled();
  mounted.rerender(view(true));
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(check).toHaveBeenCalledOnce();
  expect(mounted.queryClient.getQueryCache().getAll()[0]?.queryKey.slice(0, 2)).toEqual([
    'viewer-a',
    4,
  ]);
  act(() => original.abort());
  expect(check.mock.calls[0]?.[2]?.aborted).toBe(true);
  await act(async () => finish({ owner: 'viewer-a', ready: true, checked_at: '', services: [] }));
  expect(onReady).not.toHaveBeenCalled();
  session.subject = 'viewer-b';
  session.signal = new AbortController().signal;
  mounted.rerender(view(true, 5));
  await act(async () => {});
  expect(check).toHaveBeenCalledTimes(2);
  expect(mounted.queryClient.getQueryCache().getAll()[0]?.queryKey.slice(0, 2)).toEqual([
    'viewer-b',
    5,
  ]);
});

it('keeps the public launch bootstrap available before a viewer is known', async () => {
  session.subject = undefined;
  const report = { owner: 'visitor', ready: true, checked_at: '', services: [] };
  const check = vi.fn<ConnectionClient['check']>().mockResolvedValue(report);
  const onReady = vi.fn();
  const mounted = renderWithQueryClient(
    <QueryIdentityReady value={false}>
      <ConnectionWizard
        target={{ type: 'launch', id: 'launch' }}
        client={{ check, start: vi.fn(), cancel: vi.fn() }}
        onReady={onReady}
      />
    </QueryIdentityReady>,
  );
  await act(async () => {});
  expect(onReady).toHaveBeenCalledExactlyOnceWith(report);
  const queries = mounted.queryClient.getQueryCache().getAll();
  expect(queries.map(({ queryKey }) => queryKey.slice(0, 5))).toEqual([
    [null, 0, 'scheduled-read', 'auth', 'account'],
  ]);
  mounted.unmount();
  expect(mounted.queryClient.getQueryCache().getAll()).toEqual([]);
});

it('opens the same focused dialog before explicit Connect readiness resolves', async () => {
  let finish!: (report: Awaited<ReturnType<ConnectionClient['check']>>) => void;
  const check = vi.fn<ConnectionClient['check']>().mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  renderWithQueryClient(
    <ConnectionWizard
      target={{ type: 'agent', id: 'agent' }}
      client={{ check, start: vi.fn(), cancel: vi.fn() }}
      presentation="dialog"
      openWhileChecking
      onReady={vi.fn()}
    />,
  );
  const dialog = await screen.findByRole('dialog', { name: 'Connect required services' });
  const close = screen.getByRole('button', { name: 'Close' });
  expect(close).toHaveFocus();
  await act(async () =>
    finish({
      owner: 'viewer-a',
      ready: false,
      checked_at: '',
      services: [
        {
          service: 'code',
          display_name: 'Code',
          kind: 'nyxid',
          state: 'missing',
          connection_mode: 'hosted',
        },
      ],
    }),
  );
  expect(await screen.findByRole('button', { name: 'Connect all' })).toBeEnabled();
  expect(screen.getByRole('dialog', { name: 'Connect required services' })).toBe(dialog);
  expect(close).toHaveFocus();
});

it.each([false, true])(
  'shares readiness with a second wizard after settlement: %s',
  async (settled) => {
    const report = { owner: 'viewer-a', ready: true, checked_at: '', services: [] };
    let finish!: (value: typeof report) => void;
    const check = vi.fn<ConnectionClient['check']>(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    const client = { check, start: vi.fn(), cancel: vi.fn() };
    const firstReady = vi.fn();
    const secondReady = vi.fn();
    const view = (second: boolean) => (
      <>
        <ConnectionWizard
          target={{ type: 'agent', id: 'agent' }}
          client={client}
          onReady={firstReady}
        />
        {second && (
          <ConnectionWizard
            target={{ type: 'agent', id: 'agent' }}
            client={client}
            onReady={secondReady}
          />
        )}
      </>
    );
    const mounted = renderWithQueryClient(view(false));
    await act(async () => {});
    if (settled) await act(async () => finish(report));
    mounted.rerender(view(true));
    if (!settled) await act(async () => finish(report));
    expect(firstReady).toHaveBeenCalledExactlyOnceWith(report);
    expect(secondReady).toHaveBeenCalledExactlyOnceWith(report);
    expect(check).toHaveBeenCalledOnce();
  },
);

it.each([
  { names: 'another account', owner: 'viewer-b', ended: 1 },
  { names: 'no account', owner: '', ended: 0 },
])('ends the Agent page only if an answer names another account ($names)', async (row) => {
  const report = { owner: row.owner, ready: true, checked_at: '', services: [] };
  const endPage = vi.fn();
  const onReady = vi.fn();
  renderWithQueryClient(
    <OtherAccount value={endPage}>
      <ConnectionWizard
        target={{ type: 'agent', id: 'agent' }}
        client={{ check: async () => report, start: vi.fn(), cancel: vi.fn() }}
        expectedOwner="viewer-a"
        presentation="dialog"
        openWhileChecking
        onReady={onReady}
      />
    </OtherAccount>,
  );
  expect(await screen.findByText(/Your CMA account changed/)).toBeVisible();
  expect(onReady).not.toHaveBeenCalled();
  expect(endPage).toHaveBeenCalledTimes(row.ended);
});
