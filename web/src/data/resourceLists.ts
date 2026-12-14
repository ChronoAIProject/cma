import type { AgentProvenanceInventoryOptions } from '@cma/client';
import { focusManager, onlineManager } from '@tanstack/react-query';
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { isInventoryTaskStatus } from '../shell/navigationStatuses';
import { isLifecycleActionStatus } from '../shell/taskStatus';
import { taskTitle } from '../shell/taskTitle';
import type { ResourceViewsClient } from '../resources/client';
import { useResourceQuery } from './resourceQuery';
import { resourceRefusalStatus } from './resourceRefusal';
import { recheckWithdrawnAgent } from './resourceRecheck';
import { classifyReadFailure } from './readFailure';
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
  visible: () => boolean,
  viewRoot?: Readonly<{ current: HTMLElement | null }>,
) {
  const pageKey = JSON.stringify(options);
  const { reload, withdrawAndReload, refreshFresh, recheckContext, ...inventory } =
    useResourceQuery(client, {
      resourceClass: 'hierarchy',
      key: ['agent-inventory', pageKey],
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
  const view = useMemo(
    () => ({ context: recheckContext, client, pageKey }),
    [recheckContext, client, pageKey],
  );
  const operation = useRef<AbortController>(undefined);
  const [feedback, setFeedback] = useState<{
    view: typeof view;
    message: string;
    retryLater?: boolean;
  }>();
  useLayoutEffect(() => {
    const cancel = () => {
      operation.current?.abort();
      operation.current = undefined;
    };
    const pause = () => {
      if (!focusManager.isFocused() || document.hidden || !onlineManager.isOnline()) {
        cancel();
        setFeedback(undefined);
      }
    };
    const release = focusManager.subscribe(pause);
    const releaseOnline = onlineManager.subscribe(pause);
    document.addEventListener('visibilitychange', pause);
    return () => {
      cancel();
      release();
      releaseOnline();
      document.removeEventListener('visibilitychange', pause);
    };
  }, [view]);

  const refreshExplicitly = () => {
    if (
      !view.context.enabled ||
      operation.current ||
      !visible() ||
      !focusManager.isFocused() ||
      !onlineManager.isOnline() ||
      document.hidden
    )
      return false;
    const controller = new AbortController();
    operation.current = controller;
    const visibility = new MutationObserver(() => {
      if (!visible()) controller.abort();
    });
    for (let node = viewRoot?.current; node != null; node = node.parentElement)
      visibility.observe(node, {
        childList: true,
        attributes: true,
        attributeFilter: ['aria-hidden', 'hidden', 'inert', 'style', 'class'],
      });
    const signal = view.context.session
      ? AbortSignal.any([controller.signal, view.context.session])
      : controller.signal;
    const generation = view.context.scope.snapshot();
    setFeedback({ view, message: 'Loading Agents' });
    const run = async () => {
      let message = 'Agent inventory refreshed.';
      let retryLater = false;
      try {
        const page = await refreshFresh(signal);
        if (!page) retryLater = true;
        else if (!signal.aborted && visible()) {
          const candidates = page.items.slice(0, 50).filter(({ agent_id }) => {
            const refused = view.context.scope.current(['agent', agent_id]);
            return refused?.withdrawn && refused.generation <= generation;
          });
          if (candidates.length) setFeedback({ view, message: 'Refreshing Agent access…' });
          const deadline = AbortSignal.timeout(12_000);
          const pointSignal = AbortSignal.any([signal, deadline]);
          const outcomes = await Promise.all(
            candidates.map(({ agent_id }) =>
              recheckWithdrawnAgent(view.context, client, agent_id, {
                generation,
                shared: options.shared === true,
                signal: pointSignal,
                visible,
              }),
            ),
          );
          retryLater = deadline.aborted || outcomes.includes('retry');
        }
      } catch (error) {
        if (!signal.aborted && classifyReadFailure(error) !== 'cancelled') retryLater = true;
        else message = '';
      } finally {
        visibility.disconnect();
        if (operation.current === controller) {
          operation.current = undefined;
          if (retryLater) message = 'Agent access could not be checked. Try again later.';
          setFeedback(!signal.aborted && visible() ? { view, message, retryLater } : undefined);
        }
      }
    };
    void run();
    return true;
  };
  return {
    ...inventory,
    reload: reloadInventory,
    refreshExplicitly,
    refreshMessage: feedback?.view === view ? feedback.message : '',
    retryLater: feedback?.view === view && feedback.retryLater === true,
  };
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
