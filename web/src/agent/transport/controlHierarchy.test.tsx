import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AGENT_DETAIL } from '../../test/agent';
import { useAgentController } from '../controller';
import { binding, harness, item, json, page } from './controller.fixture';

afterEach(() => vi.useRealTimers());

async function activeAgent() {
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  const onHierarchyChange = vi.fn();
  const view = renderHook(() => useAgentController(h.client, 'agt_1', { onHierarchyChange }));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  onHierarchyChange.mockClear();
  return { h, view, onHierarchyChange };
}

it('stops the original response without refreshing the resource hierarchy', async () => {
  const { h, view, onHierarchyChange } = await activeAgent();
  await waitFor(() => expect(h.listQueued).toHaveBeenCalled());
  h.listQueued.mockClear();
  vi.useFakeTimers();
  await act(() => view.result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.control.mock.lastCall?.[0]).toBe(binding.response_id);
  expect(onHierarchyChange).not.toHaveBeenCalled();
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect(h.listQueued).not.toHaveBeenCalled();
  await act(async () => h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 }));
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect(h.listQueued).toHaveBeenCalledOnce();
});

it('admits paired Interrupt and Send without refreshing the resource hierarchy', async () => {
  const { h, view, onHierarchyChange } = await activeAgent();
  const accepted = vi.fn();
  await waitFor(() => expect(h.listQueued).toHaveBeenCalled());
  h.listQueued.mockClear();
  await act(() => view.result.current.interruptWithMessage!('Next message', accepted));
  expect(h.interrupt).toHaveBeenCalledOnce();
  expect(h.interrupt.mock.lastCall?.[0]).toBe(binding.response_id);
  expect(accepted).toHaveBeenCalledOnce();
  expect(h.post).not.toHaveBeenCalled();
  await waitFor(() => expect(h.listQueued).toHaveBeenCalledOnce());
  expect(onHierarchyChange).not.toHaveBeenCalled();
});

it('refreshes the resource hierarchy after restarting the whole Agent', async () => {
  const h = harness();
  h.client.readAgent = async () => ({
    ...AGENT_DETAIL,
    status: 'stopped',
    restartAvailable: true,
  });
  h.client.restartAgent = vi.fn(async () => undefined);
  const onHierarchyChange = vi.fn();
  const view = renderHook(() => useAgentController(h.client, 'agt_1', { onHierarchyChange }));
  await waitFor(() => expect(h.streaming).toBe(true));
  onHierarchyChange.mockClear();
  await act(() => view.result.current.restart!());
  expect(h.client.restartAgent).toHaveBeenCalledOnce();
  expect(onHierarchyChange).toHaveBeenCalledOnce();
});
