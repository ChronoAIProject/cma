import { act, renderHook, waitFor } from '@testing-library/react';
import { ApiError, createClient } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useConsoleAgentAccess } from './consoleAgentAccess';
import { useAgentController } from '../agent/controller';
import { binding, harness } from '../agent/transport/controller.fixture';
import { WIRE_AGENT } from '../test/rest';
import { AGENT_DETAIL } from '../test/agent';

const navigate = vi.fn();

beforeEach(() => {
  sessionStorage.clear();
  navigate.mockClear();
});
afterEach(() => {
  window.history.replaceState(null, '', '/');
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

it.each([
  { enabled: undefined, status: 404, path: '/agents/agt_1', redirects: false },
  { enabled: 'true', status: 403, path: '/agents/agt_1', redirects: true },
  { enabled: 'true', status: 404, path: '/agents/agt_1', redirects: true },
  { enabled: 'true', status: 503, path: '/agents/agt_1', redirects: false },
  { enabled: 'true', status: 404, path: '/event-gateway', redirects: false },
])(
  'redirects only a confirmed refusal for the current Agent route ($enabled, $status, $path)',
  async ({ enabled, status, path, redirects }) => {
    vi.stubEnv('VITE_DENIED_AGENT_HOME_ENABLED', enabled);
    window.history.replaceState(null, '', '/agents/agt_1');
    const h = harness();
    const sdk = createClient();
    let refuse!: (error: ApiError) => void;
    vi.spyOn(sdk.agents, 'readAccessible').mockReturnValue(
      new Promise((_, reject) => {
        refuse = reject;
      }),
    );
    const client = { ...h.client, resourceViews: sdk };
    const view = renderHook(() =>
      useConsoleAgentAccess(client, 'agt_1', 'alice', 0, navigate, true),
    );
    expect(navigate).not.toHaveBeenCalled();
    window.history.replaceState(null, '', path);
    await act(async () => refuse(new ApiError(status, 'Agent unavailable')));
    expect(view.result.current.personalAgentId).toBeUndefined();
    if (redirects) {
      expect(navigate).toHaveBeenCalledExactlyOnceWith(
        { kind: 'agent_manager' },
        { replace: true },
      );
    } else {
      expect(navigate).not.toHaveBeenCalled();
    }
  },
);

it('reopens retained personal routes without preparing another transport and resets on client replacement', async () => {
  const h = harness();
  const sdk = createClient({ fetch: async () => Response.json({ ...WIRE_AGENT, id: 'agt_1' }) });
  const first = { ...h.client, resourceViews: sdk };
  const prepare = vi.spyOn(h.client.agentTransport!, 'prepareOpening');
  const view = renderHook(
    ({ client, id }) => useConsoleAgentAccess(client, id, 'alice', 0, navigate, true),
    {
      initialProps: { client: first, id: 'agt_1' as string | undefined },
    },
  );
  await waitFor(() => expect(view.result.current.agentAccess.personalReady).toBe(true));
  expect(prepare).toHaveBeenCalledOnce();
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledOnce());
  expect(h.head).toHaveBeenCalledOnce();
  view.rerender({ client: first, id: undefined });
  view.rerender({ client: first, id: 'agt_1' });
  await waitFor(() => expect(view.result.current.agentAccess.state.status).toBe('ready'));
  expect(prepare).toHaveBeenCalledOnce();
  // A retained route reuses its selection; only a new client prepares fresh reads.
  expect(h.snapshot).toHaveBeenCalledOnce();
  expect(h.head).toHaveBeenCalledOnce();
  view.rerender({ client: { ...first }, id: 'agt_1' });
  await waitFor(() => expect(view.result.current.agentAccess.personalReady).toBe(true));
  expect(prepare).toHaveBeenCalledTimes(2);
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledTimes(2));
  expect(h.head).toHaveBeenCalledTimes(2);
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it('revalidates personal access without reloading usage and history for the same open Agent', async () => {
  vi.useFakeTimers();
  try {
    const h = harness();
    const sdk = createClient({
      fetch: async () =>
        Response.json({
          ...WIRE_AGENT,
          id: AGENT_DETAIL.id,
          workspace: { ...WIRE_AGENT.workspace, id: AGENT_DETAIL.workspace.id },
          sandbox: { ...WIRE_AGENT.sandbox, id: AGENT_DETAIL.sandbox.id },
        }),
    });
    const client = { ...h.client, resourceViews: sdk };
    const access = vi.spyOn(sdk.agents, 'readAccessible');
    const usage = vi.spyOn(client, 'readAgentUsage');
    const transcript = vi.spyOn(client, 'readAgentTranscript');
    const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
    const view = renderHook(() => {
      const route = useConsoleAgentAccess(client, 'agt_1', 'alice', 0, navigate, true);
      return useAgentController(client, route.personalAgentId, {
        viewerId: 'alice',
        authorizedLineage: route.agentAccess.personalLineage,
        suspended: route.accessUncertain,
      });
    });
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(1);
    expect(view.result.current.state.status).toBe('ready');
    expect(usage).toHaveBeenCalledOnce();
    for (let interval = 0; interval < 20; interval++) await advance(30_000);
    expect(access).toHaveBeenCalledTimes(21);
    expect(usage).toHaveBeenCalledOnce();
    expect(transcript).toHaveBeenCalledOnce();
    visibility.mockReturnValue('hidden');
    act(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
    await advance(35_000);
    expect(access).toHaveBeenCalledTimes(21);
    visibility.mockReturnValue('visible');
    act(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
    await advance(1);
    expect(access).toHaveBeenCalledTimes(22);
    expect(usage).toHaveBeenCalledOnce();
    expect(transcript).toHaveBeenCalledOnce();
    await act(async () => {
      h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
      h.durable(2, {
        type: 'usage_updated',
        input_tokens: 850,
        output_tokens: 54,
        context_used: 620,
        context_window: 10000,
        turn_sequence: 1,
        turn_input_tokens: 120,
        turn_output_tokens: 12,
      });
    });
    await advance(100);
    expect(view.result.current.state).toMatchObject({
      conversation: { usage: { inputTokens: 850, outputTokens: 54, contextUsed: 620 } },
    });
    expect(usage).toHaveBeenCalledOnce();
    act(() => view.result.current.reload());
    await advance(1);
    expect(usage).toHaveBeenCalledTimes(2);
    expect(transcript).toHaveBeenCalledTimes(2);
    view.unmount();
  } finally {
    vi.useRealTimers();
  }
});

it.each(['personal', 'shared', 'denied'] as const)(
  'keeps transport selection and protected loading behind %s access classification',
  async (access) => {
    const h = harness();
    const sdk = createClient({ fetch: async () => Response.json({ ...WIRE_AGENT, id: 'agt_1' }) });
    const detail = await sdk.agents.readAccessible('agt_1');
    let finish!: (value: typeof detail) => void;
    let refuse!: (error: Error) => void;
    vi.spyOn(sdk.agents, 'readAccessible').mockReturnValue(
      new Promise((resolve, reject) => {
        finish = resolve;
        refuse = reject;
      }),
    );
    vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue({
      capabilities: ['view_details', 'view_history'],
      owner: { kind: 'person', is_current_person: false },
      revalidate_at: null,
      policy_revision: 1,
    });
    const client = { ...h.client, resourceViews: sdk };
    const agentRead = vi.spyOn(client, 'readAgent');
    const view = renderHook(() => {
      const state = useConsoleAgentAccess(client, 'agt_1', 'alice', 0, navigate, true);
      const controller = useAgentController(client, state.personalAgentId, {
        viewerId: 'alice',
        suspended: state.accessUncertain,
      });
      return { state, controller };
    });
    await act(async () => {});
    expect(h.eligibility).not.toHaveBeenCalled();
    expect(h.snapshot).not.toHaveBeenCalled();
    expect(h.head).not.toHaveBeenCalled();
    expect(agentRead).not.toHaveBeenCalled();
    await act(async () => {
      if (access === 'denied') refuse(new ApiError(403, 'Access denied'));
      else finish(access === 'shared' ? { ...detail, access: 'shared' } : detail);
    });
    if (access === 'personal') {
      await waitFor(() => expect(view.result.current.controller.state.status).toBe('ready'));
      expect(agentRead).toHaveBeenCalledWith(AGENT_DETAIL.id, expect.anything());
      expect(h.snapshot).toHaveBeenCalled();
      expect(h.head).toHaveBeenCalled();
    } else {
      expect(view.result.current.state.personalAgentId).toBeUndefined();
      expect(agentRead).not.toHaveBeenCalled();
      expect(h.snapshot).not.toHaveBeenCalled();
      expect(h.head).not.toHaveBeenCalled();
      expect(view.result.current.controller.state.status).toBe('idle');
    }
    expect(h.post).not.toHaveBeenCalled();
    view.unmount();
  },
);

it('classifies a directly opened retired Agent without preparing any runtime projections', async () => {
  const h = harness();
  const sdk = createClient({
    fetch: async () =>
      Response.json({
        ...WIRE_AGENT,
        id: 'agt_1',
        sandbox: { ...WIRE_AGENT.sandbox, status: 'retired' },
      }),
  });
  const client = { ...h.client, resourceViews: sdk };
  const prepare = vi.spyOn(client.agentTransport!, 'prepareOpening');
  const read = vi.spyOn(client, 'readAgent');
  const view = renderHook(() => useConsoleAgentAccess(client, 'agt_1', 'alice', 0, navigate, true));
  await waitFor(() => expect(view.result.current.agentAccess.state.status).toBe('ready'));
  expect(view.result.current.personalAgentId).toBe('agt_1');
  expect(prepare).not.toHaveBeenCalled();
  expect(h.eligibility).not.toHaveBeenCalled();
  expect(h.snapshot).not.toHaveBeenCalled();
  expect(h.head).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
});

it('requires a new personal classification after an authentication epoch changes', async () => {
  const h = harness();
  const sdk = createClient({ fetch: async () => Response.json({ ...WIRE_AGENT, id: 'agt_1' }) });
  const read = vi.spyOn(sdk.agents, 'readAccessible');
  const client = { ...h.client, resourceViews: sdk };
  const view = renderHook(
    ({ epoch }) => useConsoleAgentAccess(client, 'agt_1', 'alice', epoch, navigate, true),
    {
      initialProps: { epoch: 7 },
    },
  );
  await waitFor(() => expect(view.result.current.agentAccess.personalReady).toBe(true));
  let finish!: (value: Awaited<ReturnType<typeof read>>) => void;
  read.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  view.rerender({ epoch: 8 });
  expect(view.result.current.personalAgentId).toBeUndefined();
  expect(view.result.current.agentAccess.personalReady).toBe(false);
  await act(async () => {
    finish(await sdk.agents.read('agt_1'));
  });
  await waitFor(() => expect(view.result.current.agentAccess.personalReady).toBe(true));
});

it.each(['client', 'agent', 'viewer', 'epoch'] as const)(
  'isolates download notices across a %s change and return to the original scope',
  async (changed) => {
    const h = harness();
    const sdk = createClient({
      fetch: async () => new Response(null, { status: 404 }),
    });
    const original = {
      client: { ...h.client, resourceViews: sdk },
      agent: 'agt_1',
      viewer: 'alice',
      epoch: 7,
    };
    const replacement = { client: { ...original.client }, agent: 'agt_2', viewer: 'bob', epoch: 8 };
    const view = renderHook(
      ({ client, agent, viewer, epoch }) =>
        useConsoleAgentAccess(client, agent, viewer, epoch, navigate, true),
      { initialProps: original },
    );
    await waitFor(() => expect(view.result.current.agentAccess.state.status).toBe('error'));
    const first = view.result.current.fileDownload.sidePanel;
    act(() => first.beginFileDownload()('First interruption'));
    expect(view.result.current.fileDownload.message).toBe('First interruption');
    const dismissFirst = view.result.current.fileDownload.dismiss;
    let finishFirst!: ReturnType<typeof first.beginFileDownload>;
    act(() => {
      finishFirst = first.beginFileDownload();
    });
    view.rerender({ ...original, [changed]: replacement[changed] });
    expect(view.result.current.fileDownload.message).toBeUndefined();
    await waitFor(() => expect(view.result.current.agentAccess.state.status).toBe('error'));
    act(() => view.result.current.fileDownload.sidePanel.beginFileDownload()('New interruption'));
    act(() => {
      first.beginFileDownload()('Stale attempt');
      finishFirst('Stale interruption');
      first.onAccessChanged('Stale refusal');
      dismissFirst();
    });
    expect(view.result.current.fileDownload.message).toBe('New interruption');
    view.rerender(original);
    await waitFor(() => expect(view.result.current.agentAccess.state.status).toBe('error'));
    act(() => finishFirst('Late interruption after returning'));
    expect(view.result.current.fileDownload.message).toBeUndefined();
  },
);

it('ignores a late interruption from an older download in the same scope', async () => {
  const h = harness();
  const fetch = vi.fn(async () => new Response(null, { status: 404 }));
  const client = { ...h.client, resourceViews: createClient({ fetch }) };
  const view = renderHook(() => useConsoleAgentAccess(client, 'agt_1', 'alice', 0, navigate, true));
  await waitFor(() => expect(view.result.current.agentAccess.state.status).toBe('error'));
  const requests = fetch.mock.calls.length;
  const { beginFileDownload } = view.result.current.fileDownload.sidePanel;
  act(() => beginFileDownload()('Prior result'));
  const dismissPrior = view.result.current.fileDownload.dismiss;
  let finishFirst!: ReturnType<typeof beginFileDownload>;
  let finishSecond!: ReturnType<typeof beginFileDownload>;
  act(() => {
    finishFirst = beginFileDownload();
    finishSecond = beginFileDownload();
  });
  expect(view.result.current.fileDownload.message).toBeUndefined();
  act(() => finishFirst('Late first interruption'));
  expect(view.result.current.fileDownload.message).toBeUndefined();
  act(() => finishSecond('Second interruption'));
  act(dismissPrior);
  expect(view.result.current.fileDownload.message).toBe('Second interruption');
  act(view.result.current.fileDownload.dismiss);
  act(() => finishSecond('Late second interruption'));
  expect(view.result.current.fileDownload.message).toBeUndefined();
  expect(fetch).toHaveBeenCalledTimes(requests);
});
