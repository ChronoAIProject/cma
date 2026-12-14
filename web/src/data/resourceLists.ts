import type { AgentProvenanceInventoryOptions } from '@cma/client';
import { useCallback } from 'react';
import { isInventoryTaskStatus } from '../shell/navigationStatuses';
import { isLifecycleActionStatus } from '../shell/taskStatus';
import { taskTitle } from '../shell/taskTitle';
import type { ResourceViewsClient } from '../resources/client';
import { useResourceQuery } from './resourceQuery';
import { resourceRefusalStatus } from './resourceRefusal';
export function useSharedAgentList(
  client: ResourceViewsClient,
  cursor: string | undefined,
  organization: string | undefined,
  shared: boolean,
  statusFilter: string,
) {
  return useResourceQuery(client, {
    resourceClass: 'hierarchy',
    key: ['shared-agents', cursor ?? null, organization ?? null, shared, statusFilter],
    retainStale: true,
    read: async (signal, evidence) => {
      // Leave time to commit the authorized inventory before its 15-second read deadline.
      const deadline = performance.now() + 12_000;
      const page = await client.agents.provenanceInventory({
        shared,
        organization,
        status: isLifecycleActionStatus(statusFilter) ? statusFilter : undefined,
        taskStatus: isInventoryTaskStatus(statusFilter) ? statusFilter : undefined,
        cursor,
        limit: 50,
        signal,
      });
      if (
        page.next !== undefined &&
        (page.next === '' || (cursor !== undefined && page.next <= cursor))
      )
        throw new Error('Shared Agent pagination did not advance. Refresh this scope.');
      let previous = cursor;
      for (const row of page.items) {
        if (previous !== undefined && row.agent_id <= previous)
          throw new Error('Shared Agent order changed. Refresh this scope.');
        previous = row.agent_id;
      }
      const items = isInventoryTaskStatus(statusFilter)
        ? page.items.filter((row) => !isLifecycleActionStatus(row.status))
        : page.items;
      // The provenance projection can retain the creation placeholder while
      // the authorized point read contains the current title.
      const titles = new Map<string, string>();
      const refused = new Set<string>();
      let next = 0;
      const worker = async () => {
        while (next < items.length) {
          signal.throwIfAborted();
          const remaining = Math.floor(deadline - performance.now());
          if (remaining <= 0) return;
          const row = items[next++]!;
          const point = ['agent', row.agent_id] as const;
          if (evidence.withdrawn(point)) continue;
          try {
            const detail = await client.agents.readAccessible(row.agent_id, {
              signal,
              timeoutMs: Math.min(3000, remaining),
            });
            signal.throwIfAborted();
            titles.set(row.agent_id, taskTitle({ id: detail.id, title: detail.title }));
          } catch (error) {
            signal.throwIfAborted();
            if (resourceRefusalStatus(error) !== undefined) {
              evidence.report(point, error);
              refused.add(row.agent_id);
            }
          }
        }
      };
      await Promise.all(Array.from({ length: Math.min(4, items.length) }, worker));
      return {
        value: { ...page, items: items.filter((row) => !refused.has(row.agent_id)), titles },
      };
    },
  });
}

export function useAgentInventoryList(
  client: ResourceViewsClient,
  options: AgentProvenanceInventoryOptions,
  cursor: string | undefined,
) {
  const { reload, withdrawAndReload, ...inventory } = useResourceQuery(client, {
    resourceClass: 'hierarchy',
    key: ['agent-inventory', JSON.stringify(options)],
    read: async (signal: AbortSignal) => {
      const page = await client.agents.provenanceInventory({ ...options, signal });
      if (
        page.next !== undefined &&
        (page.next === '' || (cursor !== undefined && page.next <= cursor))
      )
        throw new Error('Agent inventory pagination did not advance. Refresh the inventory.');
      let previous = cursor;
      for (const row of page.items) {
        if (previous !== undefined && row.agent_id <= previous)
          throw new Error('Agent inventory order changed. Refresh the inventory.');
        previous = row.agent_id;
      }
      return { value: page };
    },
  });
  const reloadInventory = useCallback(
    (refused?: boolean) => (refused === true ? withdrawAndReload() : reload()),
    [reload, withdrawAndReload],
  );
  return { ...inventory, reload: reloadInventory };
}

export function useSandboxList(
  client: ResourceViewsClient,
  organization: string | undefined,
  shared: boolean | undefined,
  cursor: string | undefined,
) {
  return useResourceQuery(client, {
    resourceClass: 'hierarchy',
    key: ['sandboxes', organization ?? null, shared ?? null, cursor ?? null],
    read: async (signal: AbortSignal) => {
      const page = await client.sandboxes.listAccessible({
        organization,
        shared,
        cursor,
        limit: 50,
        signal,
      });
      if (
        page.next !== undefined &&
        (page.next === '' || (cursor !== undefined && page.next <= cursor))
      )
        throw new Error('Sandbox pagination did not advance. Refresh this scope.');
      let previous = cursor;
      for (const row of page.items) {
        if (previous !== undefined && row.id <= previous)
          throw new Error('Sandbox inventory order changed. Refresh this scope.');
        previous = row.id;
      }
      return { value: page };
    },
  });
}
