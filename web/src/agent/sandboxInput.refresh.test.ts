import { act, renderHook } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { useSandboxInput } from './sandboxInput';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([3000, 5200, 7000])(
  'keeps five minutes of successful %i ms refreshes sendable',
  async (delayMs) => {
    vi.useFakeTimers();
    vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    const read = vi.fn(
      () =>
        new Promise<ReturnType<typeof sandboxFixture>>((resolve) => {
          setTimeout(() => resolve(sandboxFixture()), delayMs);
        }),
    );
    const client = agentClient({ readSandbox: read });
    const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
    await act(() => vi.advanceTimersByTimeAsync(delayMs));
    const end = performance.now() + 300_000;
    setTimeout(() => undefined, 300_000);
    while (performance.now() < end) {
      expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
      expect(hook.result.current.resourceAvailability.state).toBe('live');
      await act(() => vi.advanceTimersToNextTimerAsync());
    }
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
    // A slow but successful response does not introduce extra lifecycle checks.
    expect(read).toHaveBeenCalledTimes(5);
    hook.unmount();
  },
);

it.each([3000, 80_000])(
  'revalidates after %i ms hidden according to the observation age',
  async (hiddenMs) => {
    vi.useFakeTimers();
    let hidden = false;
    vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
    const read = vi.fn(
      () =>
        new Promise<ReturnType<typeof sandboxFixture>>((resolve) => {
          setTimeout(() => resolve(sandboxFixture()), 3000);
        }),
    );
    const client = agentClient({ readSandbox: read });
    const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
    await act(() => vi.advanceTimersByTimeAsync(3000));
    act(() => {
      hidden = true;
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    });
    await act(() => vi.advanceTimersByTimeAsync(hiddenMs));
    expect(read).toHaveBeenCalledTimes(1);
    await act(async () => {
      hidden = false;
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    });
    expect(read).toHaveBeenCalledTimes(hiddenMs === 3000 ? 1 : 2);
    expect(hook.result.current.inputAvailability.allowed).toBe(hiddenMs === 3000);
    if (hiddenMs === 80_000) {
      expect(hook.result.current.inputAvailability.notice).toBe('Checking Sandbox status.');
      expect(hook.result.current.resourceAvailability.state).toBe('checking');
    }
    await act(() => vi.advanceTimersByTimeAsync(3000));
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
    hook.unmount();
  },
);

it('retains the last known Sandbox but holds input across transient failures', async () => {
  vi.useFakeTimers();
  const read = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  read.mockRejectedValueOnce(new ApiError(503, 'Temporary failure'));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  expect(hook.result.current.progressObservation).toMatchObject({ stale: true });
  read.mockRejectedValueOnce(new ApiError(503, 'Temporary failure'));
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(hook.result.current.inputAvailability.notice).toContain('Reconnecting');
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(hook.result.current.inputAvailability.allowed).toBe(true);
});
it.each([401, 403, 404, 'identity'] as const)(
  'immediately withdraws retained authority on %s',
  async (failure) => {
    vi.useFakeTimers();
    const read = vi.fn(async () => sandboxFixture());
    const client = agentClient({ readSandbox: read });
    const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
    await act(() => vi.advanceTimersByTimeAsync(0));
    if (failure === 'identity')
      read.mockResolvedValueOnce({ ...sandboxFixture(), id: 'sbx_other' });
    else read.mockRejectedValueOnce(new ApiError(failure, 'Refused'));
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(hook.result.current.inputAvailability.allowed).toBe(false);
    expect(hook.result.current.progressObservation).toBeUndefined();
    hook.unmount();
  },
);

it('checks the monotonic deadline on return even if background timers were suspended', async () => {
  vi.useFakeTimers();
  let hidden = false;
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
  const read = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  act(() => {
    hidden = true;
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  read.mockImplementation(() => new Promise(() => {}));
  vi.spyOn(performance, 'now').mockReturnValue(performance.now() + 80_000);
  vi.setSystemTime(Date.now() + 80_000);
  await act(async () => {
    hidden = false;
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  expect(hook.result.current.inputAvailability.allowed).toBe(false);
  expect(hook.result.current.inputAvailability.notice).toBe('Checking Sandbox status.');
  hook.unmount();
});

it('keeps the original 90-second server floor after dispatch to a paused Sandbox', async () => {
  vi.useFakeTimers();
  const read = vi.fn(async () => sandboxFixture('paused'));
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  await act(async () => {
    const proof = await hook.result.current.verifyInput(new AbortController().signal);
    expect(proof.allowed).toBe(true);
    expect(proof.onPausedDispatch).toBeDefined();
    read.mockRejectedValueOnce(new ApiError(429, 'Wait', undefined, undefined, 90_000));
    proof.onPausedDispatch!();
  });
  expect(read).toHaveBeenCalledTimes(3);
  await act(() => vi.advanceTimersByTimeAsync(89_999));
  expect(read).toHaveBeenCalledTimes(3);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledTimes(4);
  expect(hook.result.current.inputAvailability.allowed).toBe(true);
});

it('does not restart a paused-send window on return after the monotonic deadline', async () => {
  vi.useFakeTimers();
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const read = vi.fn(async () => sandboxFixture('paused'));
  const client = agentClient({ readSandbox: read });
  const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  await act(async () => {
    const proof = await hook.result.current.verifyInput(new AbortController().signal);
    expect(proof.onPausedDispatch).toBeDefined();
    proof.onPausedDispatch!();
  });
  expect(read).toHaveBeenCalledTimes(3);
  act(() => {
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  vi.spyOn(performance, 'now').mockReturnValue(performance.now() + 35_000);
  vi.setSystemTime(Date.now() + 35_000);
  await act(async () => {
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  });
  await act(() => vi.advanceTimersByTimeAsync(20_000));
  expect(read).toHaveBeenCalledTimes(3);
});
