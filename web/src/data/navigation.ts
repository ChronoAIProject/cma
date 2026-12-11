import { useCallback, useEffect, useRef, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { SandboxSummary } from '../api/types';
import type { NavigationSandbox, NavigationState } from '../shell/navigation';
import { resourceScopeId, useResourceAuthority } from './resourceQuery';
import { readOnce, useReadRuntime, useScheduledRead } from './readScheduler';
import { sandboxLifecycleRead } from './resourceAccess';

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
  readSandbox = client.readSandbox.bind(client),
): Promise<readonly NavigationSandbox[]> {
  const summaries = await allSandboxes(client, signal);
  signal.throwIfAborted();
  const items = await Promise.all(
    summaries
      .filter((summary) => summary.status !== 'retired')
      .map(async (summary) => {
        const sandbox = await readSandbox(summary.id, { signal });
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

export function useNavigation(
  client: CmaWebClient,
  hierarchyRevision = 0,
  visible = true,
  settlements?: object,
  selectedSandboxId?: string,
): NavigationState & { refresh: () => void } {
  const authority = useResourceAuthority();
  const runtime = useReadRuntime();
  const { observation, refresh } = useScheduledRead({
    identity: [
      authority.subject ?? null,
      authority.epoch,
      'manager',
      'hierarchy',
      'personal',
      'list',
      resourceScopeId(client),
    ],
    resourceClass: 'hierarchy',
    activity: 'idle',
    enabled: visible && authority.enabled && !authority.session?.aborted,
    read: async (signal) => ({
      value: await loadNavigation(
        client,
        authority.session ? AbortSignal.any([signal, authority.session]) : signal,
        async (sandboxId, options) => {
          if (sandboxId !== selectedSandboxId) return client.readSandbox(sandboxId, options);
          const result = await readOnce(
            runtime,
            sandboxLifecycleRead({
              client,
              sandboxId,
              viewer: authority.subject ?? null,
              epoch: authority.epoch,
              enabled: visible && authority.enabled,
            }),
            options?.signal,
          );
          return result.value;
        },
      ),
    }),
  });
  const revision = useRef({ hierarchyRevision, settlements });
  useEffect(() => {
    if (
      revision.current.hierarchyRevision === hierarchyRevision &&
      revision.current.settlements === settlements
    )
      return;
    revision.current = { hierarchyRevision, settlements };
    refresh('event');
  }, [hierarchyRevision, settlements, refresh]);

  const manualRefresh = useCallback(() => refresh('user'), [refresh]);
  if (observation.kind === 'ready')
    return { status: 'ready', items: observation.result.value, refresh: manualRefresh };
  if (observation.kind === 'error' && observation.retained)
    return {
      status: 'ready',
      items: observation.retained.value,
      refreshError: 'Sandbox status could not be refreshed. Try again.',
      refresh: manualRefresh,
    };
  if (observation.kind === 'error')
    return {
      status: 'error',
      message: 'Couldn’t load your Environments. Try again.',
      refresh: manualRefresh,
    };
  return { status: 'loading', refresh: manualRefresh };
}

export function useConsoleNavigation(
  client: CmaWebClient,
  hierarchyRevision: number,
  visible: boolean,
  settlements?: object,
  selectedSandboxId?: string,
) {
  const navigation = useNavigation(
    client,
    hierarchyRevision,
    visible,
    settlements,
    selectedSandboxId,
  );
  const [revision, setRevision] = useState(0);
  const revise = useCallback(() => setRevision((value) => value + 1), []);
  const refreshNavigation = navigation.refresh;
  const refresh = useCallback(() => {
    refreshNavigation();
    revise();
  }, [refreshNavigation, revise]);
  return { navigation, refresh, revision, revise };
}
