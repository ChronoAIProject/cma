import { TransportError } from '@cma/client';
import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SandboxDetail } from '../api/types';
import { agentClient } from '../test/agent';
import { testClient } from '../test/client';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { loadNavigation, navigationAgent, useNavigation } from './navigation';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('navigation hierarchy loading', () => {
  it('detects a save beginning and finishing while Active without replacing the hierarchy during refresh', async () => {
    vi.useFakeTimers();
    const saving: SandboxDetail = {
      ...sandboxFixture(),
      lifecycle: {
        pause: { allowed: false, reason: 'checkpoint_in_progress' },
        revive: { allowed: false, reason: 'not_paused' },
      },
    };
    const readSandbox = vi
      .fn()
      .mockResolvedValueOnce(sandboxFixture())
      .mockResolvedValueOnce(saving)
      .mockResolvedValue(sandboxFixture());
    const client = agentClient({ readSandbox });
    const { result, rerender } = renderHook((revision) => useNavigation(client, revision), {
      initialProps: 0,
    });
    await act(async () => {});
    expect(result.current).toMatchObject({
      status: 'ready',
      items: [{ sandbox: { lifecycle: { pause: { allowed: true } } } }],
    });
    rerender(1);
    await act(async () => {});
    expect(result.current).toMatchObject({
      status: 'ready',
      items: [
        { sandbox: { lifecycle: { pause: { allowed: false, reason: 'checkpoint_in_progress' } } } },
      ],
    });
    rerender(2);
    await act(async () => {});
    expect(result.current).toMatchObject({
      status: 'ready',
      items: [{ sandbox: { lifecycle: { pause: { allowed: true } } } }],
    });
    expect(readSandbox).toHaveBeenCalledTimes(3);
    act(() => result.current.refresh());
    expect(result.current.status).toBe('ready');
    await act(async () => {});
  });

  it('keeps successful hierarchy data stale after failed refresh and clears the notice after recovery', async () => {
    vi.useFakeTimers();
    const readSandbox = vi
      .fn()
      .mockResolvedValueOnce(sandboxFixture())
      .mockRejectedValueOnce(new TransportError('Unavailable'))
      .mockResolvedValue(sandboxFixture());
    const client = agentClient({ readSandbox });
    const { result } = renderHook(() => useNavigation(client));
    await act(async () => {});
    await act(async () => result.current.refresh());
    expect(result.current).toMatchObject({
      status: 'ready',
      refreshError: 'Sandbox status could not be refreshed. Try again.',
      items: [{ sandbox: { id: 'sbx_1' }, workspaces: [{ agents: [{ id: 'agt_1' }] }] }],
    });
    await act(async () => result.current.refresh());
    expect(readSandbox).toHaveBeenCalledTimes(3);
    expect(result.current).not.toHaveProperty('refreshError');
  });

  it('never overlaps hierarchy reads and refreshes on visibility return, not while hidden or unmounted', async () => {
    vi.useFakeTimers();
    let resolveRead: (sandbox: SandboxDetail) => void = () => {};
    const readSandbox = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<SandboxDetail>((resolve) => {
            resolveRead = resolve;
          }),
      )
      .mockResolvedValue(sandboxFixture());
    const client = agentClient({ readSandbox });
    const { unmount } = renderHook(() => useNavigation(client));
    await act(() => vi.advanceTimersByTimeAsync(20000));
    expect(readSandbox).toHaveBeenCalledTimes(1);
    await act(async () => {
      resolveRead(sandboxFixture());
    });
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    await act(() => vi.advanceTimersByTimeAsync(60000));
    expect(readSandbox).toHaveBeenCalledTimes(1);
    hidden.mockReturnValue(false);
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    });
    expect(readSandbox).toHaveBeenCalledTimes(2);
    unmount();
    await act(() => vi.advanceTimersByTimeAsync(20000));
    expect(readSandbox).toHaveBeenCalledTimes(2);
  });

  it('follows Sandbox pages and expands public Sandbox and Workspace detail projections', async () => {
    const sandbox = sandboxFixture();
    const workspace = workspaceFixture();
    const listSandboxes = vi
      .fn()
      .mockResolvedValueOnce({ items: [sandbox], next: 'next-page' })
      .mockResolvedValueOnce({ items: [] });
    const readSandbox = vi.fn().mockResolvedValue(sandbox);
    const readWorkspace = vi.fn().mockResolvedValue(workspace);
    const client = testClient({ listSandboxes, readSandbox, readWorkspace });

    await expect(loadNavigation(client, new AbortController().signal)).resolves.toEqual([
      { sandbox, workspaces: [workspace] },
    ]);
    expect(listSandboxes).toHaveBeenNthCalledWith(
      2,
      expect.objectContaining({ cursor: 'next-page', excludeRetired: true }),
    );
    expect(listSandboxes).toHaveBeenNthCalledWith(
      1,
      expect.objectContaining({ excludeRetired: true }),
    );
    expect(readSandbox).toHaveBeenCalledWith('sbx_1', expect.any(Object));
    expect(readWorkspace).toHaveBeenCalledWith('wsp_1', expect.any(Object));
  });

  it('coalesces focus events, refreshes stale hierarchy on visibility, and responds to mutations', async () => {
    vi.useFakeTimers();
    const listSandboxes = vi.fn().mockResolvedValue({ items: [sandboxFixture()] });
    const client = agentClient({ listSandboxes });
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    const { rerender } = renderHook((revision) => useNavigation(client, revision), {
      initialProps: 0,
    });
    await act(async () => {});
    for (let index = 0; index < 14; index += 1) {
      await act(() => vi.advanceTimersByTimeAsync(1000));
      await act(async () => {
        window.dispatchEvent(new Event('focus'));
      });
    }
    expect(listSandboxes).toHaveBeenCalledOnce();
    await act(async () => {
      hidden.mockReturnValue(true);
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
      await vi.advanceTimersByTimeAsync(46000);
      expect(listSandboxes).toHaveBeenCalledOnce();
      hidden.mockReturnValue(false);
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    });
    expect(listSandboxes).toHaveBeenCalledTimes(2);
    rerender(1);
    await act(async () => {});
    expect(listSandboxes).toHaveBeenCalledTimes(3);
    await act(() => vi.advanceTimersByTimeAsync(60000));
    expect(listSandboxes).toHaveBeenCalledTimes(3);
  });

  it('aborts hidden hierarchy reads before they can expand descendants and retains the visible hierarchy', async () => {
    vi.useFakeTimers();
    let finishList: (value: { items: SandboxDetail[] }) => void = () => {};
    const listSandboxes = vi
      .fn()
      .mockResolvedValueOnce({ items: [sandboxFixture()] })
      .mockImplementationOnce(
        () =>
          new Promise<{ items: SandboxDetail[] }>((resolve) => {
            finishList = resolve;
          }),
      )
      .mockResolvedValue({ items: [sandboxFixture()] });
    const readSandbox = vi.fn().mockResolvedValue(sandboxFixture());
    const client = agentClient({ listSandboxes, readSandbox });
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    const { result } = renderHook(() => useNavigation(client));
    await act(async () => {});
    await act(async () => result.current.refresh());
    const signal = listSandboxes.mock.calls[1]![0].signal as AbortSignal;
    expect(signal.aborted).toBe(false);
    await act(async () => {
      hidden.mockReturnValue(true);
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
      finishList({ items: [sandboxFixture()] });
    });
    expect(signal.aborted).toBe(true);
    expect(readSandbox).toHaveBeenCalledOnce();
    expect(result.current).toMatchObject({
      status: 'ready',
      items: [{ sandbox: { id: 'sbx_1' } }],
    });
    expect(result.current).not.toHaveProperty('refreshError');
    await act(() => vi.advanceTimersByTimeAsync(60000));
    expect(listSandboxes).toHaveBeenCalledTimes(2);
    await act(async () => {
      hidden.mockReturnValue(false);
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    });
    expect(readSandbox).toHaveBeenCalledTimes(2);
  });

  it('rejects a non-advancing public page cursor', async () => {
    const listSandboxes = vi.fn().mockResolvedValue({ items: [], next: 'same' });
    await expect(
      loadNavigation(testClient({ listSandboxes }), new AbortController().signal),
    ).rejects.toThrow(/did not advance/i);
  });
});

describe('navigationAgent', () => {
  it('finds an Agent with the Sandbox it works in, only once the hierarchy is ready', () => {
    const sandbox = sandboxFixture();
    const workspace = workspaceFixture();
    const agent = workspace.agents[0]!;
    const ready = { status: 'ready', items: [{ sandbox, workspaces: [workspace] }] } as const;
    expect(navigationAgent(ready, agent.id)).toEqual({ agent, sandbox });
    expect(navigationAgent(ready, 'agt_missing')).toBeUndefined();
    expect(navigationAgent(ready, undefined)).toBeUndefined();
    expect(navigationAgent({ status: 'loading' }, agent.id)).toBeUndefined();
  });
});
