import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { useSandboxInput } from './sandboxInput';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('backs off unchanged lifecycle evidence despite fresh observation clocks', async () => {
  vi.useFakeTimers();
  let sandbox = sandboxFixture('reviving');
  const read = vi.fn(async () => sandbox);
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

  await advance(0);
  expect(read).toHaveBeenCalledTimes(1);
  const firstObservation = hook.result.current.progressObservation?.observedAt;
  await advance(2000);
  expect(read).toHaveBeenCalledTimes(2);
  expect(hook.result.current.progressObservation?.observedAt).not.toBe(firstObservation);
  await advance(4999);
  expect(read).toHaveBeenCalledTimes(2);
  await advance(1);
  expect(read).toHaveBeenCalledTimes(3);
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  await advance(14999);
  expect(read).toHaveBeenCalledTimes(3);
  sandbox = sandboxFixture();
  await advance(1);
  expect(read).toHaveBeenCalledTimes(4);
  expect(hook.result.current.inputAvailability.allowed).toBe(true);
  await advance(59999);
  expect(read).toHaveBeenCalledTimes(4);
  read.mockImplementation(() => new Promise(() => {}));
  await advance(10001);
  expect(read).toHaveBeenCalledTimes(5);
  expect(hook.result.current.inputAvailability.allowed).toBe(true);
  expect(hook.result.current.resourceAvailability.state).toBe('live');
  await advance(4999);
  expect(read).toHaveBeenCalledTimes(5);
  expect(hook.result.current.inputAvailability.allowed).toBe(true);
  await advance(1);
  expect(read).toHaveBeenCalledTimes(6);
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  expect(hook.result.current.resourceAvailability.state).toBe('unavailable');
});

it('does not refetch Sandbox detail for rerenders or a focus storm', async () => {
  vi.useFakeTimers();
  const read = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  for (let i = 0; i < 50; i++) {
    hook.rerender();
    act(() => window.dispatchEvent(new Event('focus')));
  }
  expect(read).toHaveBeenCalledTimes(1);
  hook.unmount();
});

it('honors a Sandbox 429 through hide/show cycles without renewing input authority', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
  const { ApiError } = await import('@cma/client');
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const read = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 20_000))
    .mockResolvedValue(sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  for (let i = 0; i < 5; i++) {
    hidden.mockReturnValue(true);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    hidden.mockReturnValue(false);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
  }
  await act(() => vi.advanceTimersByTimeAsync(19_999));
  expect(read).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledTimes(2);
  expect(hook.result.current.inputAvailability.allowed).toBe(true);
  hook.unmount();
});

it('fences backwards revisions only within the same Sandbox scope', async () => {
  vi.useFakeTimers();
  let revision = 20;
  const readSandbox = vi.fn(async (id: string) => ({
    ...sandboxFixture(),
    id,
    revision: id === 'sandbox-a' ? revision : 1,
  }));
  const client = agentClient({ readSandbox });
  const hook = renderHook(({ id }) => useSandboxInput(client, 'agent', id), {
    initialProps: { id: 'sandbox-a' },
  });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(hook.result.current.progressObservation?.sandbox.revision).toBe(20);
  revision = 19;
  await act(async () => {
    const signal = new AbortController().signal;
    await expect(hook.result.current.verifyInput(signal)).rejects.toThrow(
      /revision moved backwards/,
    );
  });
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  hook.rerender({ id: 'sandbox-b' });
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(hook.result.current.progressObservation?.sandbox).toMatchObject({
    id: 'sandbox-b',
    revision: 1,
  });
});
