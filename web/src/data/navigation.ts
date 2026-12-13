import { ApiError } from '@cma/client';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { SandboxSummary } from '../api/types';
import type { NavigationSandbox, NavigationState } from '../shell/navigation';
import { resourceScopeId, useResourceAuthority } from './resourceQuery';
import { readOnce, useReadRuntime, useScheduledRead } from './readScheduler';
import { readIsDenied } from './readPolicy';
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
  return (await readHierarchy(client, signal, readSandbox)).items;
}

async function readHierarchy(
  client: CmaWebClient,
  signal: AbortSignal,
  readSandbox: CmaWebClient['readSandbox'],
) {
  const summaries = await allSandboxes(client, signal);
  signal.throwIfAborted();
  const items = await Promise.all(
    summaries
      .filter((summary) => summary.status !== 'retired')
      .map(async (summary): Promise<NavigationSandbox | ApiError | undefined> => {
        const sandbox = await readSandbox(summary.id, { signal }).catch((error: unknown) => {
          signal.throwIfAborted();
          // A refused detail grants no access to this branch or its children.
          if (error instanceof ApiError && readIsDenied(error.status)) return error;
          throw error;
        });
        signal.throwIfAborted();
        if (sandbox instanceof ApiError) return sandbox;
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
  signal.throwIfAborted();
  const refused = items.find((item) => item instanceof ApiError);
  const available = items.filter(
    (item): item is NavigationSandbox => item !== undefined && !(item instanceof ApiError),
  );
  if (available.length === 0 && refused) throw refused;
  return { items: available, hasRefusal: refused !== undefined };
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
  const { subject, epoch, session } = authority;
  const enabled = visible && authority.enabled && !session?.aborted;
  const retryScope = useMemo(
    () => ({ client, subject, epoch, session, enabled, selectedSandboxId }),
    [client, subject, epoch, session, enabled, selectedSandboxId],
  );
  const retry = useRef<typeof retryScope>(undefined);
  const { observation, refresh } = useScheduledRead({
    identity: [
      subject ?? null,
      epoch,
      'manager',
      'hierarchy',
      'personal',
      'list',
      resourceScopeId(client),
    ],
    resourceClass: 'hierarchy',
    activity: 'idle',
    enabled,
    read: async (signal) => {
      const recheck = retry.current === retryScope;
      retry.current = undefined;
      const value = await readHierarchy(
        client,
        session ? AbortSignal.any([signal, session]) : signal,
        async (sandboxId, options) => {
          if (sandboxId !== selectedSandboxId) return client.readSandbox(sandboxId, options);
          const result = await readOnce(
            runtime,
            sandboxLifecycleRead({
              client,
              sandboxId,
              viewer: subject ?? null,
              epoch,
              enabled,
            }),
            options?.signal,
            recheck,
          );
          return result.value;
        },
      );
      return { value };
    },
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

  const manualRefresh = useCallback(() => {
    if (!enabled) return;
    retry.current = retryScope;
    refresh('user');
  }, [enabled, refresh, retryScope]);
  if (observation.kind === 'ready')
    return {
      status: 'ready',
      items: observation.result.value.items,
      ...(observation.result.value.hasRefusal && {
        refreshError: 'Some Environments could not be loaded. Try again.',
      }),
      refresh: manualRefresh,
    };
  if (observation.kind === 'error' && observation.retained)
    return {
      status: 'ready',
      items: observation.retained.value.items,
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
