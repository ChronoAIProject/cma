import { useLayoutEffect, useMemo, useState } from 'react';
import type { CmaWebClient, ReadOptions } from './api/client';
import { coalesceDetailReads } from './api/detailReads';
import type { AgentDetail } from './api/types';
import type { Conclude } from './data/read/useOutcomes';
import type { DeletionRequest } from './deletion';
import { collectDeletionEvidence, type ReadPermission } from './deletionEvidence';
import { sameDeletionRequest } from './deletionRecovery';

const completedRequests = new WeakMap<CmaWebClient, DeletionRequest[]>();

export function deletionWasSettled(client: CmaWebClient, request: DeletionRequest): boolean {
  return completedRequests.get(client)?.some((item) => sameDeletionRequest(item, request)) ?? false;
}

export interface DeletionSettlements {
  readonly client: CmaWebClient;
  readonly viewerId: string;
  readonly requests: readonly DeletionRequest[];
}

export function reconcileDeletionRequests(
  memory: readonly DeletionRequest[],
  persisted: readonly DeletionRequest[],
  settled: readonly DeletionRequest[] = [],
): readonly DeletionRequest[] {
  const requests = [
    ...memory,
    ...persisted.filter((request) => !memory.some((item) => sameDeletionRequest(item, request))),
  ];
  return requests.filter((request) => !settled.some((item) => sameDeletionRequest(item, request)));
}

export interface SelectedRetiredAgent {
  readonly detail: AgentDetail;
  readonly viewerId: string;
  readonly authEpoch: number;
}

function withClientProperty<T extends object, K extends keyof T>(
  source: T,
  key: K,
  value: T[K],
): T {
  const methods = new Map<unknown, unknown>();
  return new Proxy(source, {
    get(target, property) {
      if (property === key) return value;
      const original: unknown = Reflect.get(target, property, target);
      if (typeof original !== 'function') return original;
      if (!methods.has(original)) methods.set(original, original.bind(target));
      return methods.get(original);
    },
  });
}

/** The same read, with its outcome reported to whoever noted its start. */
function reported<T>(
  begin: (id: string) => Conclude<T>,
  read: (id: string, options?: ReadOptions) => Promise<T>,
) {
  return async (id: string, options?: ReadOptions): Promise<T> => {
    const conclude = begin(id);
    let value: T;
    try {
      value = await read(id, options);
    } catch (error) {
      if (!options?.signal?.aborted) conclude({ error: error as Error });
      throw error;
    }
    if (!options?.signal?.aborted) conclude({ value });
    return value;
  };
}

/** Reads that do not go through `useRead` yet are observed in the client of their page. */
function observeAcceptedDeletions(
  source: CmaWebClient,
  viewerId: string,
  onSettled: (request: DeletionRequest) => void,
  onAgent: (permission: ReadPermission, detail?: AgentDetail) => void,
) {
  let permission: ReadPermission | undefined;
  const completed: DeletionRequest[] = [];
  const evidence = collectDeletionEvidence(
    viewerId,
    (request) => {
      completed.push(request);
      onSettled(request);
    },
    onAgent,
  );
  const resources = source.resourceViews;
  const client: CmaWebClient = {
    ...source,
    resourceViews:
      resources &&
      withClientProperty(
        resources,
        'agents',
        withClientProperty(
          resources.agents,
          'readAccessible',
          reported(evidence.accessibleAgent, (id, options) =>
            resources.agents.readAccessible(id, options),
          ),
        ),
      ),
    readSandbox: reported(evidence.sandbox, source.readSandbox.bind(source)),
    readWorkspace: reported(evidence.workspace, source.readWorkspace.bind(source)),
    readAgent: reported(evidence.agent, source.readAgent.bind(source)),
  };

  const reads = coalesceDetailReads(client, () => permission, source);
  completedRequests.set(reads.client, completed);
  completedRequests.set(client, completed);
  return {
    client: reads.client,
    evidence,
    authorize(current: ReadPermission) {
      permission = current;
      evidence.authorize(current);
    },
    activate() {
      const deactivate = evidence.activate();
      return () => {
        deactivate();
        reads.dispose();
      };
    },
  };
}

export function useDeletionNoticeReconciliation(
  source: CmaWebClient,
  viewerId: string,
  authEpoch: number,
  authorized: boolean,
  selectedAgentId?: string,
) {
  const [settled, setSettled] = useState<DeletionSettlements>();
  const permission = useMemo(
    () => ({ source, viewerId, authEpoch, authorized, selectedAgentId }),
    [source, viewerId, authEpoch, authorized, selectedAgentId],
  );
  const [observedAgent, setObservedAgent] = useState<{
    permission: ReadPermission;
    detail?: AgentDetail;
  }>();
  const scope = useMemo(() => {
    const observed = observeAcceptedDeletions(
      source,
      viewerId,
      (request) =>
        setSettled((current) => ({
          client: observed.client,
          viewerId,
          requests: [...(current?.client === observed.client ? current.requests : []), request],
        })),
      (permission, detail) => setObservedAgent({ permission, detail }),
    );
    return observed;
  }, [source, viewerId]);
  useLayoutEffect(() => {
    scope.authorize(permission);
  }, [scope, permission]);
  useLayoutEffect(() => scope.activate(), [scope]);
  const settlements = settled?.client === scope.client ? settled : undefined;
  const selectedRetired: SelectedRetiredAgent | undefined =
    authorized && observedAgent?.permission === permission && observedAgent.detail
      ? { detail: observedAgent.detail, viewerId, authEpoch }
      : undefined;
  return {
    client: scope.client,
    evidence: scope.evidence,
    revision: settlements?.requests.length ?? 0,
    settlements,
    selectedRetired,
  };
}
