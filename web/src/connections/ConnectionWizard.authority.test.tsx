import { act } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { renderWithQueryClient } from '../test/query';
import { ConnectionWizard } from './ConnectionWizard';
import type { ConnectionClient } from './client';

const session = vi.hoisted(() => ({
  subject: 'viewer-a' as string | undefined,
  signal: undefined as AbortSignal | undefined,
}));
vi.mock('../auth/context', () => ({
  useAuthenticatedSubject: () => session.subject,
  useIdentityUncertain: () => false,
  useSessionReadSignal: () => session.signal,
}));

afterEach(() => {
  vi.useRealTimers();
  session.subject = 'viewer-a';
  session.signal = undefined;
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
  expect(mounted.queryClient.getQueryCache().getAll()).toEqual([]);
});
