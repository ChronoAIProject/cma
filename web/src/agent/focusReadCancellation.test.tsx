import { ApiError, createClient } from '@cma/client';
import { act, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { AuthContextProvider, useAuth } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { QueryIdentityProvider } from '../data/QueryIdentityProvider';
import { useQuerySession } from '../data/queryIdentity';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { useAgentController } from './controller';
import { useAgentConnectionReadiness } from './connectionReadiness';
import { useSkillCatalog } from './useSkillCatalog';
import { CmaClientProvider } from '../api/context';
import { workspaceFixture, sandboxFixture } from '../test/hierarchy';
import { useOwnerWorkspace } from '../resources/useOwnerWorkspace';
import { DesktopPanel } from './DesktopPanel';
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
      <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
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
  const page = { items: [{ id: 'skill', name: 'Skill', versions: ['1'] }] };
  const pending = deferred<typeof page>();
  const source = {
    searchSkills: vi.fn().mockReturnValueOnce(pending.promise).mockResolvedValue(page),
  };
  const view = renderHook(
    () => {
      const { state } = useAuth();
      return useSkillCatalog(source, state.status === 'authenticated', 'agt_1', 'alice');
    },
    { wrapper: auth.Wrapper },
  );
  await waitFor(() => expect(source.searchSkills).toHaveBeenCalledTimes(1));
  await act(async () => fireEvent.focus(window));
  await act(async () => new Promise((resolve) => setTimeout(resolve, 300)));
  expect(view.result.current.phase).toBe('loading');
  expect(source.searchSkills.mock.calls[0]?.[1]?.signal.aborted).toBe(true);
  await act(async () => pending.resolve({ items: [] }));
  expect(view.result.current.entries).toEqual([]);
  expect(view.result.current.failure).toBeUndefined();
  expect(source.searchSkills).toHaveBeenCalledTimes(1);
  await act(async () => auth.pending.resolve(signedIn));
  await waitFor(() => expect(view.result.current.phase).toBe('ready'));
  expect(source.searchSkills).toHaveBeenCalledTimes(2);
  expect(view.result.current.entries).toEqual(page.items);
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

it('keeps a skill catalog Retry-After and requires explicit retry after focus renewal', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const auth = authFixture();
  const source = {
    searchSkills: vi
      .fn()
      .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 60_000))
      .mockResolvedValue({ items: [{ id: 'skill', name: 'Skill', versions: ['1'] }] }),
  };
  const view = renderHook(() => useSkillCatalog(source, true, 'agt_1', 'alice'), {
    wrapper: auth.Wrapper,
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  await act(() => vi.advanceTimersByTimeAsync(200));
  expect(view.result.current).toMatchObject({ phase: 'failed', waiting: true });
  await act(async () => fireEvent.focus(window));
  await act(() => vi.advanceTimersByTimeAsync(300));
  await act(async () => auth.pending.resolve(signedIn));
  await act(() => vi.advanceTimersByTimeAsync(59_699));
  expect(source.searchSkills).toHaveBeenCalledTimes(1);
  expect(view.result.current.waiting).toBe(true);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(view.result.current.waiting).toBe(false);
  expect(source.searchSkills).toHaveBeenCalledTimes(1);
  act(() => view.result.current.retry());
  await act(() => vi.advanceTimersByTimeAsync(200));
  expect(source.searchSkills).toHaveBeenCalledTimes(2);
  expect(view.result.current.phase).toBe('ready');
});

it('keeps the Workspace observation while rechecking the session and publishes only a fresh read', async () => {
  vi.useFakeTimers();
  const auth = authFixture();
  const pending = deferred<ReturnType<typeof workspaceFixture>>();
  const readWorkspace = vi
    .fn()
    .mockResolvedValueOnce(workspaceFixture())
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValue({ ...workspaceFixture(), name: 'Fresh Workspace' });
  const client = agentClient({ readWorkspace, readSandbox: async () => sandboxFixture() });
  const view = renderHook((revision) => useOwnerWorkspace(client, 'wsp_1', revision), {
    initialProps: 0,
    wrapper: auth.Wrapper,
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(view.result.current).toMatchObject({ state: { status: 'ready', pollError: false } });
  view.rerender(1);
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(readWorkspace).toHaveBeenCalledTimes(2);
  await act(async () => fireEvent.focus(window));
  expect(readWorkspace.mock.calls[1]?.[1]?.signal?.aborted).toBe(true);
  await act(() => vi.advanceTimersByTimeAsync(300));
  expect(view.result.current).toMatchObject({
    state: { status: 'ready', pollError: false },
    revalidating: true,
  });
  expect(readWorkspace).toHaveBeenCalledTimes(2);
  await act(async () => {
    auth.pending.resolve(signedIn);
    pending.resolve({ ...workspaceFixture(), name: 'Stale Workspace' });
  });
  expect(readWorkspace).toHaveBeenCalledTimes(3);
  expect(view.result.current).toMatchObject({
    state: { status: 'ready', workspace: { name: 'Fresh Workspace' }, pollError: false },
    revalidating: false,
  });
});

const { desktopConnections } = vi.hoisted(() => ({
  desktopConnections: [] as (EventTarget & {
    disconnect: ReturnType<typeof vi.fn>;
    viewOnly: boolean;
  })[],
}));
vi.mock('./DesktopLocalTime', () => ({ DesktopLocalTime: () => null }));
vi.mock('@novnc/novnc', () => ({
  default: class extends EventTarget {
    viewOnly = true;
    canvas = document.createElement('canvas');
    disconnect = vi.fn(() => this.canvas.remove());
    focus = vi.fn();
    blur = vi.fn();
    sendKey = vi.fn();
    constructor(target: HTMLElement) {
      super();
      Object.defineProperty(this.canvas, 'getContext', {
        value: () => ({ getImageData: () => ({ data: [0, 0, 0, 255] }) }),
      });
      target.append(this.canvas);
      desktopConnections.push(this);
    }
  },
}));

function desktopFixture(auth: ReturnType<typeof authFixture>) {
  desktopConnections.length = 0;
  const sdk = createClient({ baseUrl: 'https://fixture.invalid' });
  const discover = vi.spyOn(sdk.agents, 'desktop').mockResolvedValue({
    websocket_url: '/api/v1/agents/agt_1/desktop/ws',
  });
  const client = agentClient({ resourceViews: sdk });
  const preparation = { context: {}, owner: 'alice' };
  function Desktop() {
    const { state } = useAuth();
    if (state.status !== 'authenticated') return null;
    return (
      <CmaClientProvider client={client}>
        <DesktopPanel
          agentId="agt_1"
          runtimeReady
          running={false}
          preparation={preparation}
          onClose={vi.fn()}
        />
      </CmaClientProvider>
    );
  }
  const mount = () =>
    render(
      <auth.Wrapper>
        <Desktop />
      </auth.Wrapper>,
    );
  return { discover, mount };
}

it('keeps a connected desktop through a focus-triggered session pause', async () => {
  vi.useFakeTimers();
  const auth = authFixture();
  const { discover, mount } = desktopFixture(auth);
  mount();
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(desktopConnections).toHaveLength(1);
  act(() => desktopConnections[0]!.dispatchEvent(new Event('connect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(desktopConnections[0]!.viewOnly).toBe(false);
  await act(async () => fireEvent.focus(window));
  await act(() => vi.advanceTimersByTimeAsync(300));
  expect(desktopConnections[0]!.disconnect).not.toHaveBeenCalled();
  expect(desktopConnections[0]!.viewOnly).toBe(true);
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  expect(discover).toHaveBeenCalledTimes(1);
  await act(async () => auth.pending.resolve(signedIn));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(desktopConnections).toHaveLength(1);
  expect(discover).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
});

it('defers interrupted desktop discovery until verification without spending a retry', async () => {
  vi.useFakeTimers();
  const auth = authFixture();
  const { discover, mount } = desktopFixture(auth);
  const pending = deferred<{ websocket_url: string }>();
  discover.mockReturnValueOnce(pending.promise);
  mount();
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(discover).toHaveBeenCalledTimes(1);
  await act(async () => fireEvent.focus(window));
  await act(() => vi.advanceTimersByTimeAsync(300));
  expect(discover.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  expect(discover).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('status')).toHaveTextContent('Connecting to your machine');
  await act(async () => {
    auth.pending.resolve(signedIn);
    pending.resolve({ websocket_url: '/api/v1/agents/agt_1/desktop/ws' });
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(discover).toHaveBeenCalledTimes(2);
  expect(desktopConnections).toHaveLength(1);
  expect(screen.getByRole('status')).toHaveTextContent('Connecting to your machine');
});

it.each([false, true])(
  'retains the Workspace retry deadline across focus renewal (pause outlasts deadline: %s)',
  async (outlastsDeadline) => {
    vi.useFakeTimers();
    vi.spyOn(Math, 'random').mockReturnValue(0);
    const auth = authFixture();
    const readWorkspace = vi
      .fn()
      .mockResolvedValueOnce(workspaceFixture())
      .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 60_000))
      .mockRejectedValueOnce(new ApiError(403, 'Denied'));
    const client = agentClient({ readWorkspace, readSandbox: async () => sandboxFixture() });
    const view = renderHook(() => useOwnerWorkspace(client, 'wsp_1', 0), {
      wrapper: auth.Wrapper,
    });
    await act(() => vi.advanceTimersByTimeAsync(0));
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(view.result.current.state).toMatchObject({ status: 'ready', pollError: true });
    expect(readWorkspace).toHaveBeenCalledTimes(2);
    await act(async () => fireEvent.focus(window));
    await act(() => vi.advanceTimersByTimeAsync(outlastsDeadline ? 60_000 : 300));
    expect(readWorkspace).toHaveBeenCalledTimes(2);
    await act(async () => auth.pending.resolve(signedIn));
    if (!outlastsDeadline) {
      await act(() => vi.advanceTimersByTimeAsync(59_699));
      expect(readWorkspace).toHaveBeenCalledTimes(2);
      await act(() => vi.advanceTimersByTimeAsync(1));
    }
    expect(readWorkspace).toHaveBeenCalledTimes(3);
    expect(view.result.current.state).toMatchObject({ status: 'error' });
  },
);

it('preserves desktop retry timing when the auth check completes before the server deadline', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const auth = authFixture();
  const { discover, mount } = desktopFixture(auth);
  discover.mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 60_000));
  mount();
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(discover).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('status')).toHaveTextContent('Reconnecting');
  await act(async () => fireEvent.focus(window));
  await act(() => vi.advanceTimersByTimeAsync(300));
  await act(async () => auth.pending.resolve(signedIn));
  await act(() => vi.advanceTimersByTimeAsync(59_699));
  expect(discover).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(discover).toHaveBeenCalledTimes(2);
  expect(desktopConnections).toHaveLength(1);
});

it('withdraws a retained desktop when session verification returns a different owner', async () => {
  vi.useFakeTimers();
  const auth = authFixture();
  const { discover, mount } = desktopFixture(auth);
  mount();
  await act(() => vi.advanceTimersByTimeAsync(0));
  act(() => desktopConnections[0]!.dispatchEvent(new Event('connect')));
  await act(async () => fireEvent.focus(window));
  await act(async () =>
    auth.pending.resolve({
      ...signedIn,
      user: { ...signedIn.user, id: 'bob' },
    }),
  );
  expect(desktopConnections[0]!.disconnect).toHaveBeenCalledOnce();
  expect(discover).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('status')).not.toHaveTextContent('Connected');
});

it('withdraws the previous Workspace observation when verification changes the owner', async () => {
  vi.useFakeTimers();
  const auth = authFixture();
  const pending = deferred<ReturnType<typeof workspaceFixture>>();
  const readWorkspace = vi
    .fn()
    .mockResolvedValueOnce(workspaceFixture())
    .mockReturnValueOnce(pending.promise);
  const client = agentClient({ readWorkspace, readSandbox: async () => sandboxFixture() });
  const view = renderHook(() => useOwnerWorkspace(client, 'wsp_1', 0), {
    wrapper: auth.Wrapper,
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(view.result.current.state).toMatchObject({ status: 'ready' });
  await act(async () => fireEvent.focus(window));
  await act(async () =>
    auth.pending.resolve({
      ...signedIn,
      user: { ...signedIn.user, id: 'bob' },
    }),
  );
  expect(view.result.current.state).toEqual({ status: 'loading' });
  expect(view.result.current.revalidating).toBe(true);
  expect(readWorkspace).toHaveBeenCalledTimes(2);
  await act(async () => pending.resolve({ ...workspaceFixture(), name: 'Current Workspace' }));
  expect(view.result.current.state).toMatchObject({
    status: 'ready',
    workspace: { name: 'Current Workspace' },
  });
});
