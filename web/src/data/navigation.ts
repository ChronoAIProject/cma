import { useCallback, useEffect, useMemo, useState } from 'react';
import { ApiError } from '@cma/client';
import { useAuthenticatedSubject, useSessionReadSignal } from '../auth/context';
import type { CmaWebClient } from '../api/client';
import type { SandboxSummary } from '../api/types';
import { readableError } from '../vocabulary/errors';
import type { NavigationSandbox, NavigationState } from '../shell/navigation';
import { useTransientRead } from './transientRead';
import { subscribeToPageFocus } from './pageFocus';

const REFRESH_INTERVAL_MS = 15_000;
const MAX_REFRESH_INTERVAL_MS = 60_000;

/** Ignore response ordering while tracking every mutable hierarchy boundary. */
function navigationSummary(items: readonly NavigationSandbox[]): string {
  return JSON.stringify(
    [...items]
      .sort((a, b) => a.sandbox.id.localeCompare(b.sandbox.id))
      .map(({ sandbox, workspaces }) => [
        sandbox.id,
        sandbox.status,
        sandbox.lifecycle,
        sandbox.revision,
        [...workspaces]
          .sort((a, b) => a.id.localeCompare(b.id))
          .map((workspace) => [
            workspace.id,
            workspace.status,
            workspace.revision,
            [...workspace.agents]
              .sort((a, b) => a.id.localeCompare(b.id))
              .map((agent) => [agent.id, agent.status, agent.title, agent.ownerTitle]),
          ]),
      ]),
  );
}

export async function allSandboxes(client: CmaWebClient, signal: AbortSignal) {
  const items: SandboxSummary[] = [];
  const seen = new Set<string>();
  let cursor: string | undefined;
  do {
    const page = await client.listSandboxes({ cursor, signal, excludeRetired: true });
    items.push(...page.items);
    cursor = page.next;
    if (cursor !== undefined && seen.has(cursor)) {
      throw new Error('Sandbox pagination did not advance.');
    }
    if (cursor !== undefined) seen.add(cursor);
  } while (cursor !== undefined);
  return items;
}

export async function loadNavigation(
  client: CmaWebClient,
  signal: AbortSignal,
): Promise<readonly NavigationSandbox[]> {
  const summaries = await allSandboxes(client, signal);
  signal.throwIfAborted();
  const items = await Promise.all(
    summaries
      .filter((summary) => summary.status !== 'retired')
      .map(async (summary) => {
        const sandbox = await client.readSandbox(summary.id, { signal });
        signal.throwIfAborted();
        if (sandbox.id !== summary.id)
          throw new Error('Sandbox hierarchy referred to different resources.');
        if (sandbox.status === 'retired') return undefined;
        if (sandbox.status === 'retiring') return { sandbox, workspaces: [] };
        const workspaces = await Promise.all(
          sandbox.workspaces.map(async (summary) => {
            const workspace = await client.readWorkspace(summary.id, { signal });
            if (workspace.id !== summary.id || workspace.sandboxId !== sandbox.id)
              throw new Error('Workspace hierarchy referred to different resources.');
            return workspace;
          }),
        );
        return { sandbox, workspaces };
      }),
  );
  return items.filter((item) => item !== undefined);
}

function messageOf(error: unknown): string {
  return readableError(error, 'The Sandbox hierarchy could not be loaded.');
}

export function useNavigation(
  client: CmaWebClient,
  hierarchyRevision = 0,
): NavigationState & { refresh: () => void } {
  const sessionSignal = useSessionReadSignal();
  const subject = useAuthenticatedSubject();
  const account = useMemo(() => ({ subject }), [subject]);
  const read = useTransientRead();
  const [revision, setRevision] = useState(0);
  const [snapshot, setSnapshot] = useState<{
    account: typeof account;
    state: NavigationState;
  }>();

  useEffect(() => {
    if (sessionSignal?.aborted) return;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let pending: { cancel: () => void; cancelled: boolean } | undefined;
    let refreshAfter = 0;
    let interval = REFRESH_INTERVAL_MS;
    let summary: string | undefined;
    let visibilityEpoch = 0;
    const schedule = () => {
      clearTimeout(timer);
      if (!disposed && !sessionSignal?.aborted && !document.hidden)
        timer = setTimeout(poll, Math.max(0, refreshAfter - Date.now()));
    };
    const poll = () => {
      if (disposed || sessionSignal?.aborted || pending || document.hidden) return;
      if (Date.now() < refreshAfter) {
        schedule();
        return;
      }
      clearTimeout(timer);
      const operation = read(undefined, (signal) => loadNavigation(client, signal));
      const request = { cancel: operation.cancel, cancelled: false };
      pending = request;
      const epoch = visibilityEpoch;
      void operation.result
        .then((items) => {
          if (disposed || request.cancelled || sessionSignal?.aborted) return;
          const next = navigationSummary(items);
          interval =
            next === summary
              ? Math.min(interval * 2, MAX_REFRESH_INTERVAL_MS)
              : REFRESH_INTERVAL_MS;
          summary = next;
          setSnapshot({ account, state: { status: 'ready', items } });
        })
        .catch((error: unknown) => {
          if (disposed || request.cancelled || sessionSignal?.aborted) return;
          interval = REFRESH_INTERVAL_MS;
          summary = undefined;
          const denied = error instanceof ApiError && [401, 403, 404].includes(error.status);
          setSnapshot((previous) => {
            const current = previous?.account === account ? previous.state : undefined;
            return {
              account,
              state:
                current?.status === 'ready' && !denied
                  ? {
                      ...current,
                      refreshError: 'Sandbox status could not be refreshed. Reconnecting.',
                    }
                  : { status: 'error', message: messageOf(error) },
            };
          });
        })
        .finally(() => {
          pending = undefined;
          // Focus changes and one Sandbox transition must not fan out another
          // whole-tree read. Active Agent and lifecycle views poll separately;
          // explicit mutations still refresh immediately through revision.
          refreshAfter = Date.now() + (epoch === visibilityEpoch ? interval : 0);
          schedule();
        });
    };
    const visibilityChanged = () => {
      clearTimeout(timer);
      if (document.hidden) {
        if (pending) {
          pending.cancelled = true;
          pending.cancel();
        }
      } else {
        visibilityEpoch += 1;
        interval = REFRESH_INTERVAL_MS;
        summary = undefined;
        refreshAfter = 0;
        poll();
      }
    };
    const unsubscribe = subscribeToPageFocus(visibilityChanged);
    poll();
    return () => {
      disposed = true;
      pending?.cancel();
      clearTimeout(timer);
      unsubscribe();
    };
  }, [account, client, hierarchyRevision, read, sessionSignal, revision]);

  const refresh = useCallback(() => {
    setRevision((value) => value + 1);
  }, []);

  const state = snapshot?.account === account ? snapshot.state : undefined;
  return { ...(state ?? { status: 'loading' }), refresh };
}
