import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { CmaWebClient } from './api/client';
import { CmaReadScope } from './api/context';
import type { AgentDetail } from './api/types';
import { createQueryClient } from './data/queryClient';
import { defineRead } from './data/read/spec';
import { useOutcomes } from './data/read/useOutcomes';
import { useRead } from './data/read/useRead';
import { deferred } from './data/testing/deferred.test-support';
import type { DeletionRequest } from './deletion';
import { forgetDeletion, persistDeletion, restoreDeletions } from './deletionRecovery';
import { AGENT_DETAIL, agentClient } from './test/agent';
import { useDeletionNoticeReconciliation } from './useDeletionNoticeReconciliation';

const agentRead = defineRead({
  name: 'test.agent',
  freshFor: 30_000,
  read: (client, id: string, signal) => client.readAgent(id, { signal }),
  about: (agent) => ({ agent, workspace: undefined, sandbox: undefined }),
});
const request: DeletionRequest = {
  key: 'accepted-parent',
  accepted: true,
  action: { kind: 'delete_sandbox', sandboxId: AGENT_DETAIL.sandbox.id },
};
const retired: AgentDetail = {
  ...AGENT_DETAIL,
  sandbox: { ...AGENT_DETAIL.sandbox, status: 'retired' },
};

let notice: ReturnType<typeof useDeletionNoticeReconciliation>;
function Shell({ web, children }: { readonly web: CmaWebClient; readonly children: ReactNode }) {
  notice = useDeletionNoticeReconciliation(web, 'owner', 0, true, AGENT_DETAIL.id);
  const { agent } = notice.evidence;
  useOutcomes(agentRead, (resource) =>
    resource && 'agent' in resource ? agent(resource.agent) : undefined,
  );
  return <CmaReadScope client={notice.client}>{children}</CmaReadScope>;
}

function openAgent(readAgent: CmaWebClient['readAgent']) {
  const cache = createQueryClient();
  const web = agentClient({ readAgent });
  return renderHook(() => useRead(agentRead, AGENT_DETAIL.id), {
    wrapper: ({ children }) => (
      <QueryClientProvider client={cache}>
        <Shell web={web}>{children}</Shell>
      </QueryClientProvider>
    ),
  });
}

const tick = () => act(() => vi.advanceTimersByTimeAsync(1));
beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  sessionStorage.clear();
  localStorage.clear();
});

it('concludes from a read that does not use the client of the page', async () => {
  persistDeletion('owner', request);
  const readAgent = vi.fn(async () => retired);
  openAgent(readAgent);
  await tick();
  expect(restoreDeletions('owner')).toEqual([]);
  expect(notice.settlements?.requests).toEqual([request]);
  expect(notice.selectedRetired?.detail).toEqual(retired);
  expect(readAgent).toHaveBeenCalledOnce();
});

it.each(['accepted', 'replaced'] as const)(
  'does not settle a deletion that was %s after the read began',
  async (change) => {
    persistDeletion('owner', { ...request, accepted: change !== 'accepted' });
    const answer = deferred<AgentDetail>();
    openAgent(() => answer.promise);
    await tick();
    if (change === 'replaced') forgetDeletion('owner', request.key);
    persistDeletion('owner', { ...request, key: change });
    if (change === 'accepted') forgetDeletion('owner', request.key);
    answer.resolve(retired);
    await tick();
    expect(restoreDeletions('owner').map(({ key }) => key)).toEqual([change]);
    expect(notice.revision).toBe(0);
  },
);
