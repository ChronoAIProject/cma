import { TransportError } from '@cma/client';
import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { testClient } from '../test/client';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { useNavigation } from './navigation';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function setup() {
  const sandbox = sandboxFixture();
  const workspace = workspaceFixture();
  const client = testClient({
    listSandboxes: vi.fn(async () => ({ items: [sandbox] })),
    readSandbox: vi.fn(async () => sandbox),
    readWorkspace: vi.fn(async () => workspace),
  });
  return { client, sandbox, workspace };
}

it('keeps settled hierarchy idle and refreshes on a revision or explicit request', async () => {
  vi.useFakeTimers();
  const { client, workspace } = setup();
  const { result, rerender } = renderHook((revision) => useNavigation(client, revision), {
    initialProps: 0,
  });
  await act(async () => {});
  for (const delay of [15000, 30000, 60000, 60000]) {
    await act(() => vi.advanceTimersByTimeAsync(delay));
    expect(client.listSandboxes).toHaveBeenCalledOnce();
  }
  vi.mocked(client.readWorkspace).mockResolvedValue({
    ...workspace,
    agents: workspace.agents.map((agent) => ({ ...agent, title: 'Changed elsewhere' })),
  });
  rerender(1);
  await act(async () => {});
  expect(client.listSandboxes).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({
    status: 'ready',
    items: [{ workspaces: [{ agents: [{ title: 'Changed elsewhere' }] }] }],
  });
  await act(async () => result.current.refresh());
  expect(client.listSandboxes).toHaveBeenCalledTimes(3);
  await act(() => vi.advanceTimersByTimeAsync(60000));
  expect(client.listSandboxes).toHaveBeenCalledTimes(3);
});

it('retains the hierarchy on a transient failure and recovers at the automatic deadline', async () => {
  vi.useFakeTimers();
  const { client, sandbox, workspace } = setup();
  const { result } = renderHook(() => useNavigation(client));
  await act(async () => {});
  vi.mocked(client.listSandboxes).mockRejectedValueOnce(new TransportError('Unavailable'));
  await act(async () => result.current.refresh());
  expect(client.listSandboxes).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({
    status: 'ready',
    items: [{ sandbox, workspaces: [workspace] }],
    refreshError: 'Sandbox status could not be refreshed. Try again.',
  });
  await act(() => vi.advanceTimersByTimeAsync(29_999));
  expect(client.listSandboxes).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(client.listSandboxes).toHaveBeenCalledTimes(3);
  expect(result.current).toMatchObject({
    status: 'ready',
    items: [{ sandbox, workspaces: [workspace] }],
  });
  expect(result.current).not.toHaveProperty('refreshError');
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(client.listSandboxes).toHaveBeenCalledTimes(3);
});

it('resets after visibility changes while an aborted read is still settling', async () => {
  vi.useFakeTimers();
  const { client, sandbox } = setup();
  let finish!: (value: { items: (typeof sandbox)[] }) => void;
  vi.mocked(client.listSandboxes).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  renderHook(() => useNavigation(client));
  await act(async () => {});
  const signal = vi.mocked(client.listSandboxes).mock.calls[0]?.[0]?.signal;
  expect(signal?.aborted).toBe(false);
  await act(async () => {
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    finish({ items: [sandbox] });
  });
  expect(signal?.aborted).toBe(true);
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(client.listSandboxes).toHaveBeenCalledTimes(2);
  expect(client.readSandbox).toHaveBeenCalledOnce();
});
