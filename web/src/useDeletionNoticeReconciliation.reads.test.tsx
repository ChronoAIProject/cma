import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import { createContext, useContext, type ReactNode } from 'react';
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

const Notice = createContext<ReturnType<typeof useDeletionNoticeReconciliation> | null>(null);
function Shell({ web, children }: { readonly web: CmaWebClient; readonly children: ReactNode }) {
  const notice = useDeletionNoticeReconciliation(web, 'owner', 0, true, AGENT_DETAIL.id);
  const { agent } = notice.evidence;
  useOutcomes(agentRead, (resource) =>
    resource && 'agent' in resource ? agent(resource.agent) : undefined,
  );
  return (
    <Notice value={notice}>
      <CmaReadScope client={notice.client}>{children}</CmaReadScope>
    </Notice>
  );
}

function openAgent(readAgent: CmaWebClient['readAgent']) {
  const cache = createQueryClient();
  const web = agentClient({ readAgent });
  const usePage = () => {
    useRead(agentRead, AGENT_DETAIL.id);
    return useContext(Notice);
  };
  return renderHook(usePage, {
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
  const { result } = openAgent(readAgent);
  await tick();
  expect(restoreDeletions('owner')).toEqual([]);
  expect(result.current?.settlements?.requests).toEqual([request]);
  expect(result.current?.selectedRetired?.detail).toEqual(retired);
  expect(readAgent).toHaveBeenCalledOnce();
});

it.each(['accepted', 'replaced'] as const)(
  'does not settle a deletion that was %s after the read began',
  async (change) => {
    persistDeletion('owner', { ...request, accepted: change !== 'accepted' });
    const answer = deferred<AgentDetail>();
    const { result } = openAgent(() => answer.promise);
    await tick();
    if (change === 'replaced') forgetDeletion('owner', request.key);
    persistDeletion('owner', { ...request, key: change });
    if (change === 'accepted') forgetDeletion('owner', request.key);
    answer.resolve(retired);
    await tick();
    expect(restoreDeletions('owner').map(({ key }) => key)).toEqual([change]);
    expect(result.current?.revision).toBe(0);
  },
);
