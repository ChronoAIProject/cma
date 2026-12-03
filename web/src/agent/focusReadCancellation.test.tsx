import { ApiError } from '@cma/client';
import { act, fireEvent, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { AuthContextProvider, useAuth } from '../auth/context';
import type { AuthProvider, AuthState } from '../auth/types';
import { QueryIdentityProvider } from '../data/QueryIdentityProvider';
import { useQuerySession } from '../data/queryIdentity';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { useAgentController } from './controller';
import { useAgentConnectionReadiness } from './connectionReadiness';
import { useSkillCatalog } from './useSkillCatalog';
import { binding, harness } from './transport/controller.fixture';

const signedIn: AuthState = {
  status: 'authenticated',
  user: { id: 'alice', handle: 'Fixture', capabilities: [], visitor: false },
};
const ready: ConnectionReport = {
  owner: 'alice',
  ready: true,
  checked_at: '2026-10-15T00:00:00Z',
  services: [],
};
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((yes) => {
    resolve = yes;
  });
  return { promise, resolve };
}
function authFixture() {
  const pending = deferred<AuthState>();
  const current = vi
    .fn<() => Promise<AuthState>>()
    .mockResolvedValueOnce(signedIn)
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValue(signedIn);
  const provider: AuthProvider = { current, signIn: async () => {}, signOut: async () => {} };
  function Wrapper({ children }: { children: ReactNode }) {
    return (
      <AuthContextProvider provider={provider}>
        <QueryIdentityProvider epoch={0}>{children}</QueryIdentityProvider>
      </AuthContextProvider>
    );
  }
  return { Wrapper, current, pending };
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('keeps a live Agent stream while focus pauses its metadata read', async () => {
  const auth = authFixture();
  const h = harness();
  const view = renderHook(
    () => {
      const { state } = useAuth();
      return useAgentController(h.client, 'agt_1', {
        viewerId: 'alice',
        suspended: state.status !== 'authenticated',
      });
    },
    { wrapper: auth.Wrapper },
  );
  await waitFor(() => expect(h.streaming).toBe(true));
  await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({ conversation: { activeRunId: '1' } }),
  );
  const pending = deferred<typeof AGENT_DETAIL>();
  const readAgent = vi.spyOn(h.client, 'readAgent').mockReturnValueOnce(pending.promise);
  act(() => view.result.current.refreshDetail());
  await waitFor(() => expect(readAgent).toHaveBeenCalledTimes(1));
  const before = view.result.current.state;
  const snapshots = h.snapshot.mock.calls.length;
  await act(async () => fireEvent.focus(window));
  expect(auth.current).toHaveBeenCalledTimes(2);
  await act(async () => view.result.current.refreshDetail());
  expect(readAgent).toHaveBeenCalledTimes(1);
  expect(view.result.current.state).toBe(before);
  expect(h.cancel).not.toHaveBeenCalled();
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
  readAgent.mockResolvedValue({ ...AGENT_DETAIL, title: 'Fresh metadata' });
  await act(async () => {
    auth.pending.resolve(signedIn);
    pending.resolve({ ...AGENT_DETAIL, title: 'Stale metadata' });
  });
  await waitFor(() => expect(readAgent).toHaveBeenCalledTimes(2));
  await waitFor(() =>
    expect(view.result.current.state).toMatchObject({ detail: { title: 'Fresh metadata' } }),
  );
  expect(view.result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  expect(h.cancel).not.toHaveBeenCalled();
  expect(h.snapshot).toHaveBeenCalledTimes(snapshots);
});

it('does not report connection failure while focus verifies the session', async () => {
  const auth = authFixture();
  const check = vi.spyOn(connectionClient, 'check').mockResolvedValue(ready);
  const context = {};
  const view = renderHook(
    () => {
      const { state } = useAuth();
      const session = useQuerySession();
      return {
        sessionReady: session.ready,
        ...useAgentConnectionReadiness('agt_1', 'alice', context, state.status === 'authenticated'),
      };
    },
    { wrapper: auth.Wrapper },
  );
  await waitFor(() => expect(view.result.current.verified).toEqual(ready));
  await act(async () => fireEvent.focus(window));
  expect(view.result.current.sessionReady).toBe(false);
  expect(view.result.current.error).toBeUndefined();
  expect(check).toHaveBeenCalledTimes(1);
  await act(async () => auth.pending.resolve(signedIn));
  await waitFor(() => expect(check).toHaveBeenCalledTimes(2));
  expect(view.result.current.error).toBeUndefined();
});

it('does not fail a skill catalog read while focus verifies the session', async () => {
  const auth = authFixture();
  const source = {
    searchSkills: vi
      .fn()
      .mockResolvedValue({ items: [{ id: 'skill', name: 'Skill', versions: ['1'] }] }),
  };
  const view = renderHook(
    () => {
      const { state } = useAuth();
      return useSkillCatalog(source, state.status === 'authenticated', 'agt_1', 'alice');
    },
    { wrapper: auth.Wrapper },
  );
  await waitFor(() => expect(view.result.current.phase).toBe('ready'));
  await act(async () => fireEvent.focus(window));
  await act(async () => new Promise((resolve) => setTimeout(resolve, 300)));
  expect(view.result.current.phase).toBe('ready');
  expect(view.result.current.failure).toBeUndefined();
  expect(source.searchSkills).toHaveBeenCalledTimes(1);
  await act(async () => auth.pending.resolve(signedIn));
  await waitFor(() => expect(source.searchSkills).toHaveBeenCalledTimes(2));
  expect(view.result.current.phase).toBe('ready');
});

it.each([false, true])(
  'keeps the metadata retry deadline when session renewal spans it: %s',
  async (spansDeadline) => {
    vi.useFakeTimers();
    vi.spyOn(Math, 'random').mockReturnValue(0);
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const auth = authFixture();
    const readAgent = vi.fn().mockResolvedValue(AGENT_DETAIL);
    const client = agentClient({ readAgent });
    const view = renderHook(
      () => {
        const { state } = useAuth();
        return useAgentController(client, 'agt_1', {
          viewerId: 'alice',
          suspended: state.status !== 'authenticated',
        });
      },
      { wrapper: auth.Wrapper },
    );
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(view.result.current.state).toMatchObject({ status: 'ready' });
    readAgent.mockClear();
    readAgent
      .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 60_000))
      .mockResolvedValue({ ...AGENT_DETAIL, title: 'Recovered' });
    await act(async () => view.result.current.refreshDetail());
    expect(readAgent).toHaveBeenCalledTimes(1);
    await act(() => vi.advanceTimersByTimeAsync(1000));
    await act(async () => fireEvent.focus(window));
    expect(auth.current).toHaveBeenCalledTimes(2);
    await act(async () => view.result.current.refreshDetail());
    await act(() => vi.advanceTimersByTimeAsync(spansDeadline ? 60_000 : 1000));
    expect(readAgent).toHaveBeenCalledTimes(1);
    await act(async () => auth.pending.resolve(signedIn));
    if (!spansDeadline) {
      await act(async () => view.result.current.refreshDetail());
      await act(() => vi.advanceTimersByTimeAsync(57_999));
      expect(readAgent).toHaveBeenCalledTimes(1);
      await act(() => vi.advanceTimersByTimeAsync(1));
    }
    expect(readAgent).toHaveBeenCalledTimes(2);
    expect(view.result.current.state).toMatchObject({ detail: { title: 'Recovered' } });
    await act(() => vi.advanceTimersByTimeAsync(120_000));
    expect(readAgent).toHaveBeenCalledTimes(2);
  },
);
