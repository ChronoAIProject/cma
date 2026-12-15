import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { SandboxDetail, SandboxLifecycle, SandboxStatus } from '../api/types';
import { agentClient } from '../test/agent';
import { checkpointHeldSandbox } from '../test/bootstrap';
import { sandboxFixture } from '../test/hierarchy';
import { useSandboxInput } from './sandboxInput';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('keeps a parked parent input-gated and observes it no sooner than five seconds', async () => {
  vi.useFakeTimers();
  const sandbox = transitioning('paused');
  const readSandbox = vi.fn(async () => ({
    ...sandbox,
    lifecycle: {
      ...sandbox.lifecycle!,
      revive: { allowed: false, reason: 'work_in_progress' as const },
      result: {
        state: 'failed' as const,
        code: 'runtime_update_parked',
        operationId: 'parked-image-update',
        continuing: false,
        actions: ['observe' as const],
      },
    },
  }));
  const client = agentClient({ readSandbox });
  const { result, unmount } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(async () => {});
  expect(result.current.inputAvailability.allowed).toBe(false);
  await act(() => vi.advanceTimersByTimeAsync(4999));
  expect(readSandbox).toHaveBeenCalledTimes(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(readSandbox).toHaveBeenCalledTimes(2);
  unmount();
});

function transitioning(
  status: SandboxStatus,
  operation?: SandboxLifecycle['operation'],
): SandboxDetail {
  const sandbox = sandboxFixture(status);
  return { ...sandbox, lifecycle: { ...sandbox.lifecycle!, operation } };
}

it.each([
  'provisioning',
  'pausing',
  'reviving',
  'rotating',
  'retiring',
  'retired',
  'failed',
] satisfies SandboxStatus[])(
  'holds messages for %s even without an operation projection',
  async (status) => {
    const client = agentClient({ readSandbox: async () => transitioning(status) });
    const { result } = renderHook(
      () => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability,
    );
    await act(async () => {});
    expect(result.current.allowed).toBe(false);
    expect(result.current.notice).toBeTruthy();
  },
);

it('keeps input available on an Active Sandbox even when Pause is ineligible', async () => {
  const sandbox = transitioning('active');
  const client = agentClient({
    readSandbox: async () => ({
      ...sandbox,
      lifecycle: { ...sandbox.lifecycle!, pause: { allowed: false, reason: 'not_active' } },
    }),
  });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1'));
  await act(async () => {});
  expect(result.current.inputAvailability).toEqual({ allowed: true });
  expect(result.current.resourceAvailability).toEqual({ state: 'live', runtimeVersion: '1.2.3' });
});

it.each([false, true])(
  'holds input for a retained checkpoint until a fresh read clears it (startup queue %s)',
  async (queueWhileStarting) => {
    vi.useFakeTimers();
    const readSandbox = vi
      .fn()
      .mockResolvedValueOnce(checkpointHeldSandbox())
      .mockResolvedValue(sandboxFixture());
    const client = agentClient({ readSandbox });
    const { result } = renderHook(
      () => useSandboxInput(client, 'agt_1', 'sbx_1', queueWhileStarting).inputAvailability,
    );
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(result.current.allowed).toBe(false);
    expect(result.current.notice).toContain('saving');
    await act(() => vi.advanceTimersByTimeAsync(1999));
    expect(readSandbox).toHaveBeenCalledTimes(1);
    expect(result.current.allowed).toBe(false);
    await act(() => vi.advanceTimersByTimeAsync(1));
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(result.current).toEqual({ allowed: true });
  },
);

it('still holds input when an admitted pause is present on the last Active observation', async () => {
  const client = agentClient({
    readSandbox: async () =>
      transitioning('active', {
        opKind: 'pause_sandbox',
        phase: 'executing',
        opId: 'pause-operation',
      }),
  });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability);
  await act(async () => {});
  expect(result.current.allowed).toBe(false);
  expect(result.current.notice).toContain('Pausing');
});

it.each([
  ['pause_sandbox', 'executing', 'Pausing'],
  ['pause_sandbox', 'fencing_rollback', 'Pausing'],
  ['revive_sandbox', 'executing', 'Resuming'],
  ['revive_sandbox', 'fencing_rollback', 'Resuming'],
  ['update_sandbox_image', 'executing', 'Updating environment'],
  ['update_sandbox_image', 'fencing_rollback', 'Updating environment'],
] as const)(
  'holds input for %s/%s even while the status still says Active',
  async (opKind, phase, label) => {
    const client = agentClient({
      readSandbox: async () =>
        transitioning('active', {
          opKind,
          phase,
          opId: 'current-operation',
        }),
    });
    const { result } = renderHook(
      () => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability,
    );
    await act(async () => {});
    expect(result.current.allowed).toBe(false);
    expect(result.current.notice).toContain(label);
  },
);

it.each(['work_in_progress', 'not_paused', undefined] as const)(
  'holds paused revival when public eligibility refuses it with %s',
  async (reason) => {
    const sandbox = sandboxFixture('paused');
    const client = agentClient({
      readSandbox: async () => ({
        ...sandbox,
        lifecycle: { ...sandbox.lifecycle!, revive: { allowed: false, reason } },
      }),
    });
    const { result } = renderHook(
      () => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability,
    );
    await act(async () => {});
    expect(result.current.allowed).toBe(false);
    expect(result.current.notice).toBeTruthy();
  },
);

it.each(['work_in_progress'] as const)(
  'holds input for the explicitly reported %s blocker without an operation projection',
  async (reason) => {
    const sandbox = sandboxFixture();
    const client = agentClient({
      readSandbox: async () => ({
        ...sandbox,
        lifecycle: { ...sandbox.lifecycle!, pause: { allowed: false, reason } },
      }),
    });
    const { result } = renderHook(
      () => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability,
    );
    await act(async () => {});
    expect(result.current.allowed).toBe(false);
    expect(result.current.notice).toBeTruthy();
  },
);

it('does not use unrelated Pause ineligibility as Active message eligibility', async () => {
  const sandbox = sandboxFixture();
  const client = agentClient({
    readSandbox: async () => ({
      ...sandbox,
      lifecycle: { ...sandbox.lifecycle!, pause: { allowed: false, reason: 'not_active' } },
    }),
  });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability);
  await act(async () => {});
  expect(result.current).toEqual({ allowed: true });
});

it('follows operator Pause and Resume at the lifecycle cadence and permits only settled states', async () => {
  vi.useFakeTimers();
  const operation = (
    opKind: 'pause_sandbox' | 'revive_sandbox',
    phase: 'executing' | 'fencing_rollback',
  ) => ({ opKind, phase, opId: opKind });
  const readSandbox = vi
    .fn()
    .mockResolvedValueOnce(sandboxFixture())
    .mockResolvedValueOnce(transitioning('pausing', operation('pause_sandbox', 'executing')))
    .mockResolvedValueOnce(transitioning('pausing', operation('pause_sandbox', 'fencing_rollback')))
    .mockResolvedValueOnce(sandboxFixture('paused'))
    .mockResolvedValueOnce(transitioning('reviving', operation('revive_sandbox', 'executing')))
    .mockRejectedValueOnce(new Error('read unavailable'))
    .mockResolvedValue(sandboxFixture());
  const client = agentClient({ readSandbox });
  const { result } = renderHook(() => useSandboxInput(client, 'agt_1', 'sbx_1').inputAvailability);
  await act(async () => {});
  expect(result.current.allowed).toBe(true);
  for (const interval of [60_000, 2000]) {
    await act(() => vi.advanceTimersByTimeAsync(interval));
    expect(result.current.allowed).toBe(false);
    expect(result.current.notice).toContain('Pausing');
  }
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(result.current).toEqual({ allowed: true });
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(result.current.notice).toContain('Resuming');
  expect(result.current.allowed).toBe(false);
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(result.current.notice).toContain('unavailable');
  expect(result.current.allowed).toBe(false);
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(result.current).toEqual({ allowed: true });
  expect(readSandbox).toHaveBeenCalledTimes(7);
});
