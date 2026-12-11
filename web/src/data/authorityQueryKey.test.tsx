import type { AgentBrowserClient } from '@cma/client';
import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { renderWithQueryClient } from '../test/query';
import { useOriginalRequestRead } from './agentAuxiliary/originalRequest';
import { useBrowserControlPolling } from './agentDetails/browserControlPolling';
import { useBrowserObservation } from './agentDetails/browserObservation';
import { useBootstrapRead } from './bootstrapRead';
import { useProfilePages as usePickerPages } from './profileReads';
import { useProfilePages, useProfileRead } from './profiles/queries';
import { QueryIdentityProvider } from './QueryIdentityProvider';
import { QueryAuthorityEpoch, QueryIdentityReady } from './queryIdentity';
import { useRetainedHistory } from './retainedAgentHistory';
import { deferred } from './testing/deferred.test-support';
import { useTaskExperience } from './taskExperience';
import { useTransientRead } from './transientRead';

const session = vi.hoisted(() => ({
  user: undefined as string | undefined,
  signal: undefined as AbortSignal | undefined,
}));
vi.mock('../auth/context', () => ({
  useAuthenticatedSubject: () => session.user,
  useSessionReadSignal: () => session.signal,
  useIdentityUncertain: () => false,
}));

afterEach(() => {
  session.user = undefined;
  session.signal = undefined;
});

const client = agentClient({
  readAgentOriginalRequest: vi.fn().mockResolvedValue({
    kind: 'ready',
    agentId: AGENT_DETAIL.id,
    text: 'Fixture request',
    source: 'admitted-first-task',
    turnSequence: null,
  }),
});
const browser: AgentBrowserClient = { read: vi.fn(), release: vi.fn(), configure: vi.fn() };
const binding = {};
const reconcile = async () => {};
const read = async () => 'fixture';
const list = async () => ({ items: [{ id: 'profile' }] });

const protectedReads = [
  {
    name: 'profile detail',
    useRead: () => {
      useProfileRead(client, ['draft', 'profile'], read);
    },
  },
  {
    name: 'profile list',
    useRead: () => {
      useProfilePages(client, ['owned'], list);
    },
  },
  {
    name: 'profile picker',
    useRead: (viewerId: string) => {
      usePickerPages(viewerId, client, ['owned'], list);
    },
  },
  {
    name: 'retained history',
    useRead: (viewerId: string, authEpoch: number) => {
      useRetainedHistory(client, {
        kind: 'retired',
        detail: AGENT_DETAIL,
        identity: {
          viewerId,
          authEpoch,
          agentId: AGENT_DETAIL.id,
          worktreeId: 'worktree',
          workspaceId: 'workspace',
          sandboxId: 'sandbox',
        },
      });
    },
  },
  {
    name: 'transient read',
    useRead: (viewerId: string) => {
      const start = useTransientRead();
      return () => start(viewerId, read).result;
    },
  },
  {
    name: 'original request',
    useRead: (viewerId: string, authEpoch: number) => {
      const result = useOriginalRequestRead(client, {
        viewerId,
        authEpoch,
        agentId: AGENT_DETAIL.id,
        worktreeId: 'worktree',
        workspaceId: 'workspace',
        sandboxId: 'sandbox',
      });
      return result.read;
    },
  },
  {
    name: 'Browser observation',
    useRead: (viewerId: string) => {
      useBrowserObservation(browser, AGENT_DETAIL.id, 'incarnation', false, viewerId);
    },
  },
  {
    name: 'Browser control polling',
    useRead: (viewerId: string) => {
      useBrowserControlPolling(viewerId, binding, false, reconcile);
    },
  },
];

it.each(protectedReads)(
  'scopes the cached $name key to the viewer, epoch and session lifetime',
  async ({ useRead }) => {
    let start: (() => Promise<unknown>) | undefined;
    function View({ viewerId, epoch }: { viewerId: string; epoch: number }) {
      const request = useRead(viewerId, epoch);
      start = typeof request === 'function' ? request : undefined;
      return null;
    }
    function view(user: string, epoch: number) {
      session.user = user;
      session.signal = new AbortController().signal;
      return (
        <QueryAuthorityEpoch value={epoch}>
          <View viewerId={user} epoch={epoch} />
        </QueryAuthorityEpoch>
      );
    }

    const rendered = renderWithQueryClient(view('viewer-a', 4));
    const cache = rendered.queryClient.getQueryCache();
    const keys = [];
    for (const [user, epoch] of [
      ['viewer-a', 4],
      ['viewer-b', 4],
      ['viewer-a', 5],
      ['viewer-a', 5],
    ] as const) {
      if (keys.length) rendered.rerender(view(user, epoch));
      const result = start?.();
      const key = cache.getAll().at(-1)?.queryKey;
      await act(async () => {
        await result;
      });
      keys.push(key);
      expect(key?.slice(0, 2)).toEqual([user, epoch]);
      expect(key?.[2]).toEqual({ source: expect.any(Number), lifetime: expect.any(Number) });
    }
    expect(new Set(keys.map((key) => (key?.[2] as { lifetime: number }).lifetime)).size).toBe(4);
    expect(new Set(keys.map((key) => (key?.[2] as { source: number }).source)).size).toBe(1);
  },
);

it('scopes task experience to viewer and epoch and cancels the previous session on the same key', async () => {
  type Read = NonNullable<CmaWebClient['taskExperience']>['read'];
  type Policy = Awaited<ReturnType<Read>>;
  const first = deferred<Policy>();
  const second = deferred<Policy>();
  const third = deferred<Policy>();
  const fourth = deferred<Policy>();
  const read = vi
    .fn<Read>()
    .mockReturnValueOnce(first.promise)
    .mockReturnValueOnce(second.promise)
    .mockReturnValueOnce(third.promise)
    .mockReturnValueOnce(fourth.promise);
  const source = agentClient({ taskExperience: { read } });
  let current: ReturnType<typeof useTaskExperience>;
  function Consumer({ viewer }: { viewer: string }) {
    current = useTaskExperience(source, viewer);
    return null;
  }
  function view(viewer: string, epoch: number, lifetime: AbortController) {
    session.user = viewer;
    session.signal = lifetime.signal;
    return (
      <QueryIdentityProvider epoch={epoch}>
        <Consumer viewer={viewer} />
      </QueryIdentityProvider>
    );
  }
  const policy = (viewer: string, admitted: boolean): Policy => ({
    object: 'cma.ui.task_experience',
    schema_version: 1,
    account_id: viewer,
    capabilities: {
      task_home_admission: admitted,
      suggested_followup_admission: false,
      desktop_enable: false,
      browser_takeover: false,
      replay_presentation: false,
    },
  });
  let lifetime = new AbortController();
  const rendered = renderWithQueryClient(view('viewer-a', 4, lifetime));
  const key = (viewer: string, epoch: number) => {
    const scoped = rendered.queryClient
      .getQueryCache()
      .getAll()
      .find(
        ({ queryKey }) =>
          queryKey[0] === viewer && queryKey[1] === epoch && queryKey[6] === 'task-experience',
      )?.queryKey;
    expect(scoped).toEqual([
      viewer,
      epoch,
      'scheduled-read',
      'manager',
      'account',
      viewer,
      'task-experience',
      expect.any(Number),
    ]);
    return scoped;
  };
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  const a4 = key('viewer-a', 4);
  await act(async () => lifetime.abort());
  expect(read.mock.calls[0]?.[0]?.signal?.aborted).toBe(true);

  lifetime = new AbortController();
  rendered.rerender(view('viewer-b', 4, lifetime));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  expect(key('viewer-b', 4)).not.toEqual(a4);
  await act(async () => first.resolve(policy('viewer-a', true)));
  expect(current!).toMatchObject({ confirmed: false, task_home_admission: false });
  await act(async () => lifetime.abort());
  expect(read.mock.calls[1]?.[0]?.signal?.aborted).toBe(true);

  lifetime = new AbortController();
  rendered.rerender(view('viewer-a', 5, lifetime));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
  const a5 = key('viewer-a', 5);
  expect(a5).not.toEqual(a4);
  await act(async () => lifetime.abort());
  expect(read.mock.calls[2]?.[0]?.signal?.aborted).toBe(true);

  rendered.rerender(view('viewer-a', 5, new AbortController()));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(4));
  expect(key('viewer-a', 5)).toEqual(a5);
  await act(async () => {
    second.resolve(policy('viewer-b', true));
    third.resolve(policy('viewer-a', true));
  });
  expect(current!).toMatchObject({ confirmed: false, task_home_admission: false });
  await act(async () => fourth.resolve(policy('viewer-a', false)));
  expect(current!).toMatchObject({ confirmed: true, task_home_admission: false });
});

it('gives the same profile read independent keys across API sources', () => {
  session.user = 'viewer-a';
  session.signal = new AbortController().signal;
  function View({ source }: { source: object }) {
    useProfileRead(source, ['draft', 'profile'], read);
    return null;
  }
  const { queryClient } = renderWithQueryClient(
    <>
      <View source={{}} />
      <View source={{}} />
    </>,
  );
  const keys = queryClient
    .getQueryCache()
    .getAll()
    .map(({ queryKey }) => queryKey);
  expect(keys).toHaveLength(2);
  expect(keys[0]?.slice(0, 2)).toEqual(keys[1]?.slice(0, 2));
  expect(keys[0]?.[2]).not.toEqual(keys[1]?.[2]);
  expect(keys[0]?.slice(3)).toEqual(keys[1]?.slice(3));
});

it('uses the explicit Browser viewer when the view has no authenticated shell', () => {
  function View({ viewer }: { viewer: string }) {
    useBrowserObservation(browser, AGENT_DETAIL.id, 'incarnation', false, viewer);
    useBrowserControlPolling(viewer, binding, false, reconcile);
    return null;
  }

  const rendered = renderWithQueryClient(<View viewer="viewer-a" />);
  rendered.rerender(<View viewer="viewer-b" />);
  const activeKeys = rendered.queryClient
    .getQueryCache()
    .getAll()
    .filter((query) => query.getObserversCount() === 1)
    .map(({ queryKey }) => queryKey.slice(0, 2));
  expect(activeKeys).toEqual([
    ['viewer-b', 0],
    ['viewer-b', 0],
  ]);
});

it.each(['public', 'session bootstrap'])(
  'runs %s reads before authority is ready in a separate cache',
  async (kind) => {
    let start!: ReturnType<typeof useBootstrapRead>;
    function View() {
      start = useBootstrapRead();
      return null;
    }
    const { queryClient } = renderWithQueryClient(
      <QueryIdentityReady value={false}>
        <View />
      </QueryIdentityReady>,
    );
    const read = vi.fn(async () => kind);
    const request = start(read);
    expect(queryClient.getQueryCache().getAll()).toEqual([]);
    await expect(request.result).resolves.toBe(kind);
    expect(read).toHaveBeenCalledOnce();
    expect(queryClient.getQueryCache().getAll()).toEqual([]);
  },
);

it('withdraws retained history until the matching session is ready', async () => {
  const readAgentTranscript = vi.fn(agentClient().readAgentTranscript);
  const source = agentClient({ readAgentTranscript });
  const presentation = {
    kind: 'retired' as const,
    detail: AGENT_DETAIL,
    identity: {
      viewerId: 'viewer-a',
      authEpoch: 4,
      agentId: AGENT_DETAIL.id,
      worktreeId: 'worktree',
      workspaceId: 'workspace',
      sandboxId: 'sandbox',
    },
  };
  let history: ReturnType<typeof useRetainedHistory>;
  function View() {
    history = useRetainedHistory(source, presentation);
    return null;
  }
  function view(ready: boolean) {
    return (
      <QueryAuthorityEpoch value={4}>
        <QueryIdentityReady value={ready}>
          <View />
        </QueryIdentityReady>
      </QueryAuthorityEpoch>
    );
  }
  session.user = 'viewer-a';
  const lifetime = new AbortController();
  session.signal = lifetime.signal;
  const mounted = renderWithQueryClient(view(false));
  await act(async () => {});
  expect(readAgentTranscript).not.toHaveBeenCalled();
  session.user = 'viewer-b';
  mounted.rerender(view(true));
  await act(async () => {});
  expect(history!.status).toBe('unconfirmed');
  expect(readAgentTranscript).not.toHaveBeenCalled();

  session.user = 'viewer-a';
  mounted.rerender(view(true));
  await act(async () => {});
  expect(history!.status).toBe('ready');
  act(() => lifetime.abort());
  expect(history!.status).toBe('unconfirmed');

  const nextLifetime = new AbortController();
  session.signal = nextLifetime.signal;
  let finish!: (value: Awaited<ReturnType<typeof readAgentTranscript>>) => void;
  readAgentTranscript.mockReturnValueOnce(new Promise((resolve) => (finish = resolve)));
  mounted.rerender(view(true));
  await act(async () => {});
  expect(history!.status).toBe('loading');
  act(() => nextLifetime.abort());
  expect(readAgentTranscript.mock.calls[1]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish(await agentClient().readAgentTranscript(AGENT_DETAIL.id)));
  expect(history!.status).toBe('unconfirmed');
});
