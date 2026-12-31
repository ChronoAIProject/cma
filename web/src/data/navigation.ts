import { ApiError } from '@cma/client';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import type { SandboxSummary, WorkspaceDetail } from '../api/types';
import type { NavigationSandbox, NavigationState } from '../shell/navigation';
import { resourceScopeId, useResourceAuthority } from './resourceQuery';
import { readOnce, useReadRuntime, useScheduledRead } from './readScheduler';
import { readIsDenied } from './readPolicy';
import { scheduledReadKey } from './readIdentity';
import { sandboxLifecycleRead } from './resourceAccess';
import { personalNavigation } from './resourceProjection';
import { resourceRefusals, type ResourcePoint } from './resourceRefusal';
import type { ReadIdentity } from './readIdentity';
import { takeAgentStartupRead } from './agentStartupReads';
import { sandboxSummary } from '../api/rest/hierarchy';

type NavigationPublication = Omit<Awaited<ReturnType<typeof readHierarchy>>, 'items'> & {
  readonly items: readonly NavigationSandbox[];
  readonly generation: number;
  readonly omitted: readonly ResourcePoint[];
};

function maskNavigation(
  sample: NavigationPublication,
  scope: ReturnType<typeof resourceRefusals>,
  revision: number,
): NavigationPublication {
  const omitted = [...sample.omitted];
  const items = personalNavigation(sample.items, (point) => {
    if (!scope.blocks(point, Math.min(sample.generation, revision))) return false;
    omitted.push(point);
    return true;
  });
  return { ...sample, items, omitted };
}

function hasChangingAgent(workspace: WorkspaceDetail) {
  return workspace.agents.some(
    ({ status }) => status === 'stopping' || status === 'restarting' || status === 'deleting',
  );
}

function navigationResult(value: NavigationPublication) {
  const pending = value.items.some(({ workspaces }) => workspaces.some(hasChangingAgent));
  return { value, activity: pending ? ('pending' as const) : undefined };
}

async function readWorkspace(
  client: CmaWebClient,
  signal: AbortSignal,
  sandboxId: string,
  workspaceId: string,
) {
  const workspace = await client.readWorkspace(workspaceId, { signal });
  if (workspace.id !== workspaceId || workspace.sandboxId !== sandboxId)
    throw new Error('Workspace hierarchy referred to different resources.');
  return workspace;
}

async function refreshChangingAgents(
  client: CmaWebClient,
  signal: AbortSignal,
  previous: NavigationPublication,
) {
  const items = await Promise.all(
    previous.items.map(async ({ sandbox, workspaces }) => ({
      sandbox,
      workspaces: await Promise.all(
        workspaces.map((workspace) =>
          hasChangingAgent(workspace)
            ? readWorkspace(client, signal, sandbox.id, workspace.id)
            : workspace,
        ),
      ),
    })),
  );
  signal.throwIfAborted();
  return { ...previous, items };
}

export async function allSandboxes(
  client: CmaWebClient,
  signal: AbortSignal,
  firstPage?: ReturnType<CmaWebClient['listSandboxes']>,
) {
  const items: SandboxSummary[] = [];
  const seen = new Set<string>();
  let cursor: string | undefined;
  do {
    const page = await (firstPage ??
      client.listSandboxes({ cursor, signal, excludeRetired: true }));
    firstPage = undefined;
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
  return (await readHierarchy(client, signal, summaries, readSandbox)).items;
}

async function readHierarchy(
  client: CmaWebClient,
  signal: AbortSignal,
  summaries: readonly SandboxSummary[],
  readSandbox: CmaWebClient['readSandbox'],
  omitBlockedPoint: (point: ResourcePoint) => boolean = () => false,
) {
  signal.throwIfAborted();
  const items = await Promise.all(
    summaries
      .filter((summary) => summary.status !== 'retired')
      .map(async (summary): Promise<NavigationSandbox | ApiError | undefined> => {
        const point: ResourcePoint = ['sandbox', summary.id];
        if (omitBlockedPoint(point)) return undefined;
        const sandbox = await readSandbox(summary.id, { signal }).catch((error: unknown) => {
          signal.throwIfAborted();
          // A refused detail grants no access to this branch or its children.
          if (error instanceof ApiError && readIsDenied(error.status)) return error;
          throw error;
        });
        signal.throwIfAborted();
        if (omitBlockedPoint(point)) return undefined;
        if (sandbox instanceof ApiError) return sandbox;
        if (sandbox.id !== summary.id)
          throw new Error('Sandbox hierarchy referred to different resources.');
        if (sandbox.status === 'retired') return undefined;
        if (sandbox.status === 'retiring') return { sandbox, workspaces: [] };
        const workspaces = await Promise.all(
          sandbox.workspaces.map(async (summary) => {
            if (omitBlockedPoint(['workspace', summary.id])) return undefined;
            return readWorkspace(client, signal, sandbox.id, summary.id);
          }),
        );
        return { sandbox, workspaces: workspaces.filter((workspace) => workspace !== undefined) };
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
): NavigationState & { refresh: () => void; refreshFromEvent: () => void } {
  const authority = useResourceAuthority();
  const runtime = useReadRuntime();
  const { subject, epoch, session } = authority;
  const enabled = visible && authority.enabled && !session?.aborted;
  const source = detailReadSource(client).resourceViews ?? client.resourceViews;
  const scope = resourceRefusals(
    runtime.queryClient,
    subject ?? 'standalone',
    epoch,
    resourceScopeId(source),
  );
  const refusalRevision = useSyncExternalStore(scope.subscribe, scope.snapshot);
  const identity: ReadIdentity = [
    subject ?? null,
    epoch,
    'manager',
    'hierarchy',
    'personal',
    'list',
    resourceScopeId(client),
  ];
  const projection = JSON.stringify(scheduledReadKey(identity));
  const refusalScope = useMemo(
    () => ({ client, subject, epoch, session, runtime }),
    [client, subject, epoch, session, runtime],
  );
  const retained = useRef<{
    scope: typeof refusalScope;
    loadedRevision?: number;
    refusals: Map<string, { error: ApiError; retryAt: number }>;
  }>(undefined);
  useEffect(
    () => () => {
      if (retained.current?.scope === refusalScope) retained.current = undefined;
    },
    [refusalScope],
  );
  const retryScope = useMemo(
    () => ({ refusalScope, enabled, selectedSandboxId }),
    [refusalScope, enabled, selectedSandboxId],
  );
  const retry = useRef<typeof retryScope>(undefined);
  const requestedRevision = useRef(0);
  const { observation, refresh } = useScheduledRead<NavigationPublication>({
    identity,
    resourceClass: 'hierarchy',
    activity: 'idle',
    enabled,
    read: async (signal, _publish, previous) => {
      const generation = scope.snapshot();
      const recheck = retry.current === retryScope;
      retry.current = undefined;
      // An idle detail query can be collected while its Sandbox is still in the tree.
      if (retained.current?.scope !== refusalScope)
        retained.current = { scope: refusalScope, refusals: new Map() };
      const current = retained.current;
      const { refusals } = current;
      const lifetime = session ? AbortSignal.any([signal, session]) : signal;
      const requested = requestedRevision.current;
      // Only a scheduled tick can reuse the tree. User actions, resource events
      // and permission changes need a fresh inventory even during an Agent transition.
      if (
        previous?.activity === 'pending' &&
        current.loadedRevision === requested &&
        previous.value.generation === generation &&
        !recheck
      ) {
        const updated = await refreshChangingAgents(client, lifetime, previous.value);
        return navigationResult(maskNavigation(updated, scope, generation));
      }
      const firstPage = takeAgentStartupRead(session, subject, lifetime, 'sandboxes')?.then(
        ({ items, next }) => ({ items: items.map(sandboxSummary), next }),
      );
      const summaries = await allSandboxes(client, lifetime, firstPage);
      lifetime.throwIfAborted();
      if (refusals.size) {
        const listed = new Set(
          summaries.filter(({ status }) => status !== 'retired').map(({ id }) => id),
        );
        for (const id of refusals.keys()) if (!listed.has(id)) refusals.delete(id);
      }
      const readSandbox: CmaWebClient['readSandbox'] = async (sandboxId) => {
        const detail = sandboxLifecycleRead({
          client,
          sandboxId,
          viewer: subject ?? null,
          epoch,
          enabled,
        });
        const key = scheduledReadKey(detail.identity);
        const rememberRefusal = () => {
          const state = runtime.queryClient.getQueryState(key);
          const error = state?.error;
          if (state && error instanceof ApiError && readIsDenied(error.status)) {
            const refusal = { error, retryAt: state.errorUpdatedAt + (error.retryAfterMs ?? 0) };
            refusals.set(sandboxId, refusal);
            return refusal;
          }
          if (state?.status === 'success') refusals.delete(sandboxId);
          return refusals.get(sandboxId);
        };
        const refusal = rememberRefusal();
        if (refusal && (!recheck || refusal.retryAt > Date.now())) throw refusal.error;
        try {
          const result = await readOnce(runtime, detail, lifetime, recheck);
          refusals.delete(sandboxId);
          return result.value;
        } catch (error) {
          if (!lifetime.aborted) rememberRefusal();
          throw error;
        }
      };
      const omitted: ResourcePoint[] = [];
      const value = await readHierarchy(client, lifetime, summaries, readSandbox, (point) => {
        if (!scope.blocks(point, generation)) return false;
        omitted.push(point);
        return true;
      });
      current.loadedRevision = requested;
      return navigationResult(maskNavigation({ ...value, generation, omitted }, scope, generation));
    },
  });
  const refreshFromEvent = useCallback(() => {
    requestedRevision.current++;
    refresh('event');
  }, [refresh]);
  const revision = useRef({ hierarchyRevision, settlements });
  useEffect(() => {
    if (
      revision.current.hierarchyRevision === hierarchyRevision &&
      revision.current.settlements === settlements
    )
      return;
    revision.current = { hierarchyRevision, settlements };
    refreshFromEvent();
  }, [hierarchyRevision, settlements, refreshFromEvent]);

  const manualRefresh = useCallback(() => {
    if (!enabled) return;
    retry.current = retryScope;
    requestedRevision.current++;
    refresh('user');
  }, [enabled, refresh, retryScope]);
  const refreshActions = { refresh: manualRefresh, refreshFromEvent };
  const publication =
    observation.kind === 'ready'
      ? observation.result.value
      : observation.kind === 'error'
        ? observation.retained?.value
        : undefined;
  const masked = useMemo(
    () => publication && maskNavigation(publication, scope, refusalRevision),
    [publication, scope, refusalRevision],
  );
  useLayoutEffect(() => {
    if (enabled && masked && scope.refreshProjection(projection, masked.omitted, masked.generation))
      refreshFromEvent();
  }, [enabled, masked, projection, refreshFromEvent, scope]);
  if (observation.kind === 'ready')
    return {
      status: 'ready',
      items: masked?.items ?? [],
      ...(observation.result.value.hasRefusal && {
        refreshError: 'Some Environments could not be loaded. Try again.',
      }),
      ...refreshActions,
    };
  if (observation.kind === 'error' && masked)
    return {
      status: 'ready',
      items: masked.items,
      refreshError: 'Sandbox status could not be refreshed. Try again.',
      ...refreshActions,
    };
  if (observation.kind === 'error')
    return {
      status: 'error',
      message: 'Couldn’t load your Environments. Try again.',
      ...refreshActions,
    };
  return { status: 'loading', ...refreshActions };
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
  const refreshNavigation = navigation.refreshFromEvent;
  const refresh = useCallback(() => {
    refreshNavigation();
    revise();
  }, [refreshNavigation, revise]);
  return { navigation, refresh, revision, revise };
}
