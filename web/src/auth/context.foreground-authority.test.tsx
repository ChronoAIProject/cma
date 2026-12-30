import { deferred } from '../data/testing/deferred.test-support';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { QueryIdentityProvider, ReadRuntimeProvider } from '../data/QueryIdentityProvider';
import { bindAuthRuntime, createReadRuntime } from '../data/readRuntime';
import { useResourceAuthority } from '../data/resourceQuery';
import { useTransientRead } from '../data/transientRead';
import { useEffect } from 'react';
import { AuthContextProvider, useAuth } from './context';
import { tabCleanup } from '../tabCleanup';
import { readCurrentAccount } from './retryMetadata';
import type { AuthProvider, AuthState } from './types';

const owner = (id: string): AuthState => ({
  status: 'authenticated',
  user: { id, handle: id, capabilities: [], visitor: false },
});

afterEach(() => vi.restoreAllMocks());

function mount() {
  const current = vi.fn<AuthProvider['current']>().mockResolvedValue(owner('owner'));
  const provider = { current, signIn: vi.fn(), signOut: vi.fn() };
  const runtime = createReadRuntime();
  bindAuthRuntime(provider, runtime);
  const abort = vi.fn();
  const read = vi.fn((signal: AbortSignal) => {
    signal.addEventListener('abort', abort, { once: true });
    return new Promise<string>(() => {});
  });
  function View() {
    const { retry, signOut } = useAuth();
    const authority = useResourceAuthority();
    const start = useTransientRead();
    useEffect(() => {
      if (!authority.enabled || authority.subject !== 'owner') return;
      const request = start('owner', read);
      void request.result.catch((error: unknown) => {
        if (!request.cancelled) throw error;
      });
      return request.cancel;
    }, [authority.enabled, authority.subject, start]);
    return (
      <>
        <output>{authority.subject ?? 'checking'}</output>
        <button onClick={retry}>Retry verification</button>
        <button onClick={() => void signOut()}>Sign out</button>
      </>
    );
  }
  const view = render(
    <ReadRuntimeProvider runtime={runtime}>
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
        <QueryIdentityProvider epoch={1}>
          <View />
        </QueryIdentityProvider>
      </AuthContextProvider>
    </ReadRuntimeProvider>,
  );
  return { view, current, provider, read, abort };
}

function changeVisibility() {
  const visibility = vi.spyOn(document, 'visibilityState', 'get');
  return (visible: boolean) => {
    visibility.mockReturnValue(visible ? 'visible' : 'hidden');
    return act(async () => fireEvent(document, new Event('visibilitychange', { bubbles: true })));
  };
}

it.each(['focus', 'visibilitychange'])(
  'resumes an interrupted owner read once after fresh confirmation on %s',
  async (event) => {
    const { current, provider, read, abort } = mount();
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    const held = deferred<AuthState>();
    current.mockReturnValueOnce(held.promise);
    const setVisible = changeVisibility();
    await setVisible(false);
    expect(abort).toHaveBeenCalledOnce();
    expect(current).toHaveBeenCalledOnce();
    const after = Date.now();
    await setVisible(true);
    const target = event === 'focus' ? window : document;
    const dispatch = () =>
      fireEvent(target, new Event(event, { bubbles: event === 'visibilitychange' }));
    await act(async () => dispatch());
    expect(abort).toHaveBeenCalledOnce();
    expect(current).toHaveBeenCalledTimes(2);
    const shared = readCurrentAccount(provider, undefined, after);
    await act(async () => {
      dispatch();
      dispatch();
    });
    expect(read).toHaveBeenCalledOnce();
    expect(screen.getByText('owner')).toBeVisible();
    await act(async () => held.resolve(owner('owner')));
    await expect(shared).resolves.toEqual(owner('owner'));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    expect(current).toHaveBeenCalledTimes(2);
    expect(abort).toHaveBeenCalledOnce();
  },
);

it('keeps an older foreground attempt from restoring reads after a second suspension', async () => {
  const { current, read, abort } = mount();
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  const old = deferred<AuthState>();
  const latest = deferred<AuthState>();
  current.mockReturnValueOnce(old.promise).mockReturnValueOnce(latest.promise);
  const setVisible = changeVisibility();
  await setVisible(false);
  await setVisible(true);
  await setVisible(false);
  await setVisible(true);
  await waitFor(() => expect(current).toHaveBeenCalledTimes(3));
  await act(async () => old.resolve(owner('owner')));
  expect(read).toHaveBeenCalledOnce();
  expect(abort).toHaveBeenCalledOnce();
  await act(async () => latest.resolve(owner('different-owner')));
  expect(screen.getByText('different-owner')).toBeVisible();
  expect(read).toHaveBeenCalledOnce();
});

it('rebounds from a cached page only after the current account attempt completes', async () => {
  const { current, read, abort } = mount();
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  const prior = deferred<AuthState>();
  const restored = deferred<AuthState>();
  current.mockReturnValueOnce(prior.promise).mockReturnValueOnce(restored.promise);
  await act(async () =>
    fireEvent.click(screen.getByRole('button', { name: 'Retry verification' })),
  );
  expect(current).toHaveBeenCalledTimes(2);
  await act(async () =>
    fireEvent(window, new PageTransitionEvent('pagehide', { persisted: true })),
  );
  expect(screen.getByText('checking')).toBeVisible();
  expect(abort).toHaveBeenCalledOnce();
  await act(async () =>
    fireEvent(window, new PageTransitionEvent('pageshow', { persisted: true })),
  );
  await act(async () => prior.resolve({ status: 'anonymous' }));
  await waitFor(() => expect(current).toHaveBeenCalledTimes(3));
  expect(read).toHaveBeenCalledOnce();
  await act(async () => restored.resolve(owner('owner')));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
});

it('renews once when overlapping offline and hidden gaps end', async () => {
  const { current, read, abort } = mount();
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  const renewal = deferred<AuthState>();
  const setVisible = (visible: boolean) => {
    visibility.mockReturnValue(visible ? 'visible' : 'hidden');
    fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  };
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  current.mockReturnValueOnce(renewal.promise);
  try {
    await act(async () => fireEvent(window, new Event('offline')));
    expect(abort).toHaveBeenCalledOnce();
    await act(async () => {
      setVisible(false);
      fireEvent(window, new Event('online'));
    });
    expect(current).toHaveBeenCalledOnce();
    await act(async () => {
      setVisible(true);
      fireEvent.focus(window);
      fireEvent(window, new Event('online'));
    });
    expect(current).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenCalledOnce();
    await act(async () => renewal.resolve(owner('owner')));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    expect(current).toHaveBeenCalledTimes(2);
  } finally {
    await act(async () => {
      setVisible(true);
      fireEvent(window, new Event('online'));
    });
  }
});

it('leaves the protected lifetime intact across a regular account heartbeat', async () => {
  vi.useFakeTimers();
  try {
    const { current, read, abort } = mount();
    await act(async () => vi.advanceTimersByTimeAsync(0));
    expect(read).toHaveBeenCalledOnce();
    await act(async () => vi.advanceTimersByTimeAsync(30_000));
    expect(current).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenCalledOnce();
    expect(abort).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});

it('keeps protected reads suspended until the renewal retry floor has elapsed', async () => {
  vi.useFakeTimers();
  try {
    const { current, read } = mount();
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(0);
    expect(read).toHaveBeenCalledOnce();
    current.mockResolvedValueOnce({
      status: 'error',
      reason: 'service_unavailable',
      message: 'Verification temporarily unavailable',
      retry: { kind: 'http', status: 503 },
    });
    const setVisible = changeVisibility();
    await setVisible(false);
    await setVisible(true);
    await advance(2999);
    await act(async () => {
      fireEvent.focus(window);
      fireEvent(window, new Event('online'));
    });
    expect(current).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenCalledOnce();
    await advance(1);
    expect(current).toHaveBeenCalledTimes(3);
    expect(read).toHaveBeenCalledTimes(2);
    await advance(100);
    expect(current).toHaveBeenCalledTimes(3);
  } finally {
    vi.useRealTimers();
  }
});

it.each(['sign out', 'unmount'])(
  'does not resume protected reads when the user chooses to %s during account renewal',
  async (action) => {
    const { view, current, provider, read, abort } = mount();
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    const held = deferred<AuthState>();
    current.mockReturnValueOnce(held.promise);
    const setVisible = changeVisibility();
    await setVisible(false);
    await setVisible(true);
    expect(current).toHaveBeenCalledTimes(2);
    expect(abort).toHaveBeenCalledOnce();
    if (action === 'sign out') {
      await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Sign out' })));
      expect(provider.signOut).toHaveBeenCalledOnce();
    } else {
      view.unmount();
    }
    await act(async () => held.resolve(owner('owner')));
    expect(read).toHaveBeenCalledOnce();
    expect(abort).toHaveBeenCalledOnce();
    expect(screen.queryByText('owner')).not.toBeInTheDocument();
  },
);
