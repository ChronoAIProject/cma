import { act, renderHook } from '@testing-library/react';
import { focusManager, QueryClientProvider } from '@tanstack/react-query';
import { createElement, type ReactNode } from 'react';
import { IdentityChangedError } from '../agent/transport/identity';
import { useActiveCommandReview } from '../agent/transport/activeCommandReview';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createReadRuntime } from './readRuntime';

const tick = () => vi.advanceTimersByTimeAsync(0);
beforeEach(() => {
  vi.useFakeTimers();
  focusManager.setFocused(true);
});
afterEach(() => {
  focusManager.setFocused(undefined);
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('delivers an active command review to a second controller on the same source', async () => {
  const runtime = createReadRuntime();
  const readCommand = vi.fn().mockResolvedValue({
    status: 'completed',
    review_required: true,
    receipt: { agent_id: 'agent', command_id: 'command', response_id: 'response' },
    turn_sequence: 1,
  });
  const responses = { readCommand };
  const binding = { commandId: 'command', responseId: 'response', turnSequence: 1 } as Parameters<
    typeof useActiveCommandReview
  >[1];
  const identityChanged = () => false;
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: runtime.queryClient }, children);
  const mount = () => {
    const source = {
      owner: 'owner',
      authorize: async () => undefined,
      journal: { agentId: 'agent', queuedInputs: { managedCommands: () => new Set<string>() } },
      responses,
    } as unknown as Parameters<typeof useActiveCommandReview>[0];
    return renderHook(() => useActiveCommandReview(source, binding, identityChanged), { wrapper });
  };
  const first = mount();
  await act(() => tick());
  expect(first.result.current).toMatchObject({ commandId: 'command', kind: 'review' });
  const second = mount();
  await act(() => tick());
  expect(second.result.current).toMatchObject({ commandId: 'command', kind: 'review' });
  expect(readCommand).toHaveBeenCalledOnce();
  first.unmount();
  second.unmount();
  runtime.queryClient.clear();
});

it('delivers an identity change to every surviving active-review subscriber', async () => {
  const runtime = createReadRuntime();
  let reject!: (error: Error) => void;
  const readCommand = vi.fn(
    () =>
      new Promise((_resolve, fail) => {
        reject = fail;
      }),
  );
  const responses = { readCommand };
  const binding = { commandId: 'command', responseId: 'response', turnSequence: 1 } as Parameters<
    typeof useActiveCommandReview
  >[1];
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: runtime.queryClient }, children);
  const mount = (onIdentityChange: (error: unknown) => boolean) => {
    const source = {
      owner: 'owner',
      authorize: async () => undefined,
      journal: { agentId: 'agent', queuedInputs: { managedCommands: () => new Set<string>() } },
      responses,
    } as unknown as Parameters<typeof useActiveCommandReview>[0];
    return renderHook(() => useActiveCommandReview(source, binding, onIdentityChange), { wrapper });
  };
  const detached = vi.fn(() => true);
  const firstSurvivor = vi.fn(() => true);
  const secondSurvivor = vi.fn(() => true);
  const first = mount(detached);
  const second = mount(firstSurvivor);
  const third = mount(secondSurvivor);
  await act(() => tick());
  first.unmount();
  const failure = new IdentityChangedError();
  await act(async () => reject(failure));
  expect(detached).not.toHaveBeenCalled();
  expect(firstSurvivor).toHaveBeenCalledExactlyOnceWith(failure);
  expect(secondSurvivor).toHaveBeenCalledExactlyOnceWith(failure);
  expect(readCommand).toHaveBeenCalledOnce();
  second.unmount();
  third.unmount();
  runtime.queryClient.clear();
});
