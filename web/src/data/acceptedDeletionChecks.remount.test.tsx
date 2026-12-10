import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, renderHook } from '@testing-library/react';
import { ApiError } from '@cma/client';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { DeletionRequest } from '../deletion';
import { persistDeletion, restoreDeletions } from '../deletionRecovery';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { useDeletionNoticeReconciliation } from '../useDeletionNoticeReconciliation';
import { useAcceptedDeletionChecks } from './acceptedDeletionChecks';
import { createQueryClient } from './queryClient';

const receipt: DeletionRequest = {
  action: { kind: 'delete_sandbox', sandboxId: 'sbx_1' },
  key: 'remount-receipt',
  accepted: true,
};

function setup() {
  persistDeletion('owner', receipt);
  const readSandbox = vi.fn().mockResolvedValue(sandboxFixture('retiring'));
  const source = agentClient({ readSandbox });
  const queryClient = createQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  const mount = (authEpoch = 1, viewerId = 'owner', client = source) =>
    renderHook(
      () => {
        const observed = useDeletionNoticeReconciliation(client, viewerId, authEpoch, true);
        useAcceptedDeletionChecks(observed.client, viewerId, authEpoch, [receipt]);
        return observed;
      },
      { wrapper },
    );
  return { readSandbox, mount };
}

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => {
  localStorage.clear();
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it.each([401, 403])(
  'keeps a %i refusal latched across remounts under the same authority',
  async (status) => {
    const { mount, readSandbox } = setup();
    readSandbox.mockRejectedValueOnce(new ApiError(status, 'Synthetic denial'));
    const first = mount();
    await advance(2000);
    expect(readSandbox).toHaveBeenCalledOnce();
    first.unmount();
    const second = mount();
    await advance(360_000);
    expect(readSandbox).toHaveBeenCalledOnce();
    expect(restoreDeletions('owner')).toEqual([receipt]);
    second.unmount();

    readSandbox.mockResolvedValue(sandboxFixture('retired'));
    const fresh = mount(2);
    await advance(2000);
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(fresh.result.current.settlements?.requests).toEqual([receipt]);
  },
);

it('preserves remaining backoff and the exhausted budget across remounts', async () => {
  const { mount, readSandbox } = setup();
  const first = mount();
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledOnce();
  await advance(1000);
  first.unmount();

  const second = mount();
  await advance(1999);
  expect(readSandbox).toHaveBeenCalledOnce();
  await advance(1);
  expect(readSandbox).toHaveBeenCalledTimes(2);
  await advance(120_000);
  expect(readSandbox).toHaveBeenCalledTimes(5);
  second.unmount();

  mount();
  await advance(120_000);
  expect(readSandbox).toHaveBeenCalledTimes(5);
  expect(restoreDeletions('owner')).toEqual([receipt]);
});

it.each(['viewer', 'source'] as const)(
  'keeps a refusal isolated when the %s changes',
  async (change) => {
    const { mount, readSandbox } = setup();
    readSandbox.mockRejectedValueOnce(new ApiError(403, 'Synthetic denial'));
    const first = mount();
    await advance(2000);
    first.unmount();

    const viewer = change === 'viewer' ? 'other-owner' : 'owner';
    persistDeletion(viewer, receipt);
    const otherClient = change === 'source' ? agentClient({ readSandbox }) : undefined;
    mount(1, viewer, otherClient);
    await advance(2000);
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(restoreDeletions('owner')).toEqual([receipt]);
  },
);
