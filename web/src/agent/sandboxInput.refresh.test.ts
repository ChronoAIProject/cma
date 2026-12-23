import { act, renderHook } from '@testing-library/react';
import { ApiError, TransportError } from '@cma/client';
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

it.each([
  ['503', new ApiError(503, 'Temporary failure'), 5000],
  ['429', new ApiError(429, 'Busy', undefined, undefined, 10_000), 10_000],
  ['network', new TransportError('Offline'), 5000],
] as const)(
  'keeps the last known Sandbox through one %s and holds input on the second failure',
  async (_name, failure, retryMs) => {
    vi.useFakeTimers();
    const read = vi.fn(async () => sandboxFixture());
    const client = agentClient({ readSandbox: read });
    const hook = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(0);
    const healthy = hook.result.current.progressObservation;
    const resources = hook.result.current.resourceAvailability;
    read.mockRejectedValueOnce(failure);
    await advance(60_000);
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
    expect(hook.result.current.progressObservation).toEqual(healthy);
    expect(hook.result.current.resourceAvailability).toEqual(resources);
    await advance(retryMs - 1);
    expect(read).toHaveBeenCalledTimes(2);
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
    expect(hook.result.current.progressObservation).toEqual(healthy);
    read.mockRejectedValueOnce(new ApiError(503, 'Temporary failure'));
    await advance(1);
    expect(hook.result.current.inputAvailability.notice).toContain('Reconnecting');
    expect(hook.result.current.inputAvailability.allowed).toBe(false);
    expect(hook.result.current.progressObservation).toMatchObject({ stale: true });
    await advance(5000);
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
    read.mockRejectedValueOnce(failure);
    await advance(60_000);
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
    await advance(retryMs);
    expect(hook.result.current.inputAvailability).toEqual({ allowed: true });
  },
);

it('requires a fresh Send check during the first failed refresh', async () => {
  vi.useFakeTimers();
  const readSandbox = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  readSandbox
    .mockRejectedValueOnce(new ApiError(503, 'Temporary failure'))
    .mockResolvedValueOnce(sandboxFixture('failed'));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(result.current.inputAvailability.allowed).toBe(true);
  await act(async () => {
    const checked = await result.current.verifyInput(new AbortController().signal);
    expect(checked.allowed).toBe(false);
  });
  expect(readSandbox).toHaveBeenCalledTimes(3);
  expect(result.current.inputAvailability.allowed).toBe(false);
});

it.each([401, 403, 404])('locks immediately when the retry returns %i', async (status) => {
  vi.useFakeTimers();
  const read = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  await advance(0);
  read.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
  await advance(60_000);
  expect(result.current.inputAvailability.allowed).toBe(true);
  read.mockRejectedValueOnce(new ApiError(status, 'Refused'));
  await advance(5000);
  expect(result.current.inputAvailability.allowed).toBe(false);
  expect(result.current.progressObservation).toBeUndefined();
  read.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
  await advance(5000);
  expect(read).toHaveBeenCalledTimes(3);
  expect(result.current.inputAvailability.allowed).toBe(false);
});

it.each(['paused', 'retired'] as const)(
  'does not restore Active after the newer %s status and a 503',
  async (status) => {
    vi.useFakeTimers();
    const active = sandboxFixture();
    const changed = { ...sandboxFixture(status), revision: active.revision + 1 };
    const read = vi
      .fn(async () => active)
      .mockResolvedValueOnce(active)
      .mockResolvedValueOnce(changed);
    const client = agentClient({ readSandbox: read });
    const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(0);
    await advance(60_000);
    expect(result.current.progressObservation?.sandbox).toEqual(changed);
    read.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
    act(() => result.current.refreshParent());
    await advance(0);
    expect(read).toHaveBeenCalledTimes(3);
    expect(result.current.inputAvailability.allowed).toBe(false);
    expect(result.current.progressObservation).toMatchObject({ sandbox: changed, stale: true });
  },
);

it.each(['access', 'Agent', 'Sandbox', 'account'] as const)(
  'does not retain the previous sample across a change of %s',
  async (change) => {
    vi.useFakeTimers();
    const read = vi.fn(async () => ({ ...sandboxFixture(), owner: 'first-owner' }));
    const client = agentClient({ readSandbox: read });
    const initial = { agent: 'agt_1', sandbox: 'sbx_1', account: 'first-owner' };
    const { result, rerender } = renderHook(
      ({ agent, sandbox, account }: typeof initial) =>
        useSandboxInput(client, agent || undefined, sandbox, false, undefined, account),
      { initialProps: initial },
    );
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(0);
    expect(result.current.inputAvailability.allowed).toBe(true);
    read.mockRejectedValue(new ApiError(503, 'Unavailable'));
    await advance(60_000);
    expect(result.current.inputAvailability.allowed).toBe(true);
    rerender({
      agent: change === 'access' ? '' : change === 'Agent' ? 'agt_2' : initial.agent,
      sandbox: change === 'Sandbox' ? 'sbx_2' : initial.sandbox,
      account: change === 'account' ? 'second-owner' : initial.account,
    });
    await advance(0);
    expect(result.current.inputAvailability.allowed).toBe(false);
    if (change !== 'Agent') expect(result.current.progressObservation).toBeUndefined();
    await advance(5000);
    expect(result.current.inputAvailability.allowed).toBe(false);
    if (change === 'access') expect(read).toHaveBeenCalledTimes(2);
  },
);

it('locks when the last successful read reaches 75 seconds despite Retry-After', async () => {
  vi.useFakeTimers();
  const read = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  await advance(0);
  read.mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 20_000));
  await advance(74_999);
  expect(result.current.inputAvailability.allowed).toBe(true);
  await advance(1);
  expect(result.current.inputAvailability.allowed).toBe(false);
  expect(result.current.progressObservation).toMatchObject({ stale: true });
  expect(read).toHaveBeenCalledTimes(2);
  await advance(5000);
  expect(result.current.inputAvailability.allowed).toBe(true);
});

it('ends grace when Agent detail reports a different parent status', async () => {
  vi.useFakeTimers();
  const read = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox: read });
  const { result, rerender } = renderHook(
    (status: 'active' | 'paused') =>
      useSandboxInput(client, 'agt_1', 'sbx_1', false, undefined, undefined, false, status),
    { initialProps: 'active' },
  );
  await act(() => vi.advanceTimersByTimeAsync(0));
  read.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(result.current.inputAvailability.allowed).toBe(true);
  rerender('paused');
  expect(result.current.inputAvailability.allowed).toBe(false);
  rerender('active');
  expect(result.current.inputAvailability.allowed).toBe(false);
});

it('applies a changed Sandbox state on the retry after one failed refresh', async () => {
  vi.useFakeTimers();
  const readSandbox = vi.fn(async () => sandboxFixture());
  const client = agentClient({ readSandbox });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(() => vi.advanceTimersByTimeAsync(0));
  readSandbox
    .mockRejectedValueOnce(new ApiError(503, 'Temporary failure'))
    .mockResolvedValueOnce(sandboxFixture('failed'));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(result.current.inputAvailability.allowed).toBe(true);
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(result.current.inputAvailability).toEqual({
    allowed: false,
    notice: 'This Sandbox is unavailable. Messages cannot be sent.',
  });
  expect(result.current.progressObservation).toMatchObject({
    stale: false,
    sandbox: { status: 'failed' },
  });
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
