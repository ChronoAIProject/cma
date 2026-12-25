import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { AGENT_DETAIL, agentClient } from '../../test/agent';
import { sandboxFixture } from '../../test/hierarchy';
import { BOOTSTRAP_AGENT, bootstrapSandbox } from '../../test/bootstrap';
import type { SandboxDetail } from '../../api/types';
import { useAgentController } from '../controller';
import { olderProtocol } from '../olderProtocol.fixture';
import { harness } from './controller.fixture';

const starting = {
  ...AGENT_DETAIL,
  status: 'starting' as const,
  firstMessage: { state: 'queued' as const, queuedAt: AGENT_DETAIL.createdAt },
};
const parent = sandboxFixture();
const preparing: SandboxDetail = {
  ...parent,
  lifecycle: { ...parent.lifecycle!, pause: { allowed: false, reason: 'work_in_progress' } },
};
beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('durably queues bootstrap input during provisioning without claiming runtime readiness', async () => {
  const h = harness();
  const detail = vi.spyOn(h.client, 'readAgent').mockResolvedValue(BOOTSTRAP_AGENT);
  vi.spyOn(h.client, 'readSandbox').mockResolvedValue(bootstrapSandbox());
  const view = renderHook(() => useAgentController(h.client, 'agt_1', { viewerId: 'alice' }));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  expect(detail.mock.calls.length).toBeGreaterThanOrEqual(2);
  expect(view.result.current.resourceAvailability.state).toBe('inactive');
  const accepted = vi.fn();
  const text = 'Queue after the original first message';
  act(() => {
    expect(view.result.current.messages.send(text, undefined, accepted)).toBe(true);
  });
  await waitFor(() => expect(accepted).toHaveBeenCalledOnce());
  expect(h.post).toHaveBeenCalledOnce();
  expect(view.result.current.state).toMatchObject({
    detail: { status: 'starting', firstMessage: { state: 'queued' } },
  });
  expect(view.result.current.input.messages).toMatchObject([
    { text, delivery: { phase: 'accepted', commandId: 'cmd_1' } },
  ]);
  expect(h.client.runAgent).not.toHaveBeenCalled();
  view.unmount();
});

it('invalidates a captured bootstrap send when current lineage proof is withdrawn', async () => {
  vi.useFakeTimers();
  const h = harness();
  const detail = vi.spyOn(h.client, 'readAgent').mockResolvedValue(BOOTSTRAP_AGENT);
  vi.spyOn(h.client, 'readSandbox').mockResolvedValue(bootstrapSandbox());
  const view = renderHook(() => useAgentController(h.client, 'agt_1', { viewerId: 'alice' }));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(view.result.current.inputAvailability.allowed).toBe(true);
  const { send } = view.result.current.messages;
  detail.mockResolvedValue({ ...BOOTSTRAP_AGENT, bootstrap: undefined });
  await act(() => vi.advanceTimersByTimeAsync(1500));
  expect(view.result.current.inputAvailability.allowed).toBe(false);
  act(() => {
    expect(send('Do not send from stale bootstrap proof')).toBe(false);
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it.each([
  ['with valid server lineage', BOOTSTRAP_AGENT, bootstrapSandbox()],
  ['of an existing tab', starting, preparing],
] as const)('holds early input on AG-UI %s', async (_name, agent, sandbox) => {
  const runAgent = vi.fn();
  const client = agentClient({
    ...olderProtocol(),
    readAgent: async () => agent,
    readSandbox: async () => sandbox,
    runAgent,
  });
  const view = renderHook(() => useAgentController(client, 'agt_1', { viewerId: 'alice' }));
  await waitFor(() => expect(view.result.current.progressObservation).toBeDefined());
  await waitFor(() => expect(view.result.current.input.blocked).toBe('sandbox'));
  await act(async () => {
    expect(view.result.current.messages.send('Do not submit through AG-UI')).toBe(false);
  });
  expect(runAgent).not.toHaveBeenCalled();
  view.unmount();
});

it.each([
  [
    'provision rollback',
    {
      ...parent,
      lifecycle: {
        ...parent.lifecycle!,
        operation: { opId: 'rollback', opKind: 'provision_sandbox', phase: 'fencing_rollback' },
      },
    },
  ],
  [
    'operation',
    {
      ...parent,
      lifecycle: {
        ...parent.lifecycle!,
        operation: { opKind: 'pause_sandbox', phase: 'executing', opId: AGENT_DETAIL.createdAt },
      },
    },
  ],
  ['paused', sandboxFixture('paused')],
  ['missing lifecycle', { ...parent, lifecycle: undefined }],
] as const)('refuses Starting input with %s even through a direct send', async (_name, sandbox) => {
  const h = harness();
  vi.spyOn(h.client, 'readAgent').mockResolvedValue(starting);
  vi.spyOn(h.client, 'readSandbox').mockResolvedValue(sandbox);
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(view.result.current.progressObservation).toBeDefined());
  expect(view.result.current.inputAvailability.allowed).toBe(false);
  await act(async () => {
    expect(view.result.current.messages.send('Hold this message')).toBe(false);
  });
  expect(h.post).not.toHaveBeenCalled();
  expect(h.client.runAgent).not.toHaveBeenCalled();
  view.unmount();
});

it('invalidates a captured early-send callback after a parent observation becomes stale', async () => {
  vi.useFakeTimers();
  const h = harness();
  vi.spyOn(h.client, 'readAgent').mockResolvedValue(starting);
  vi.spyOn(h.client, 'readSandbox')
    .mockResolvedValueOnce(preparing)
    .mockRejectedValue(new Error('offline'));
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(view.result.current.inputAvailability.allowed).toBe(true);
  const { send } = view.result.current.messages;
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(view.result.current.inputAvailability.allowed).toBe(false);
  act(() => {
    expect(send('Stale callback')).toBe(false);
    expect(view.result.current.messages.send('Current callback')).toBe(false);
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});
