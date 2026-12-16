import type {
  AccessibleSandboxDetail,
  AccessibleSandboxSummary,
  AccessibleWorkspaceDetail,
  AgentProvenanceInventoryItem,
  EffectiveAccess,
} from '@cma/client';
import type { AppRoute } from '../routing/routes';
import type { NavigationSandbox } from '../shell/navigation';
import type { ResourcePoint } from './resourceRefusal';

type Hidden = (point: ResourcePoint) => boolean;

interface Page<Row> {
  readonly items: readonly Row[];
  readonly next?: string;
}

type AgentPage = Page<AgentProvenanceInventoryItem>;

function filter<Row>(rows: readonly Row[], keep: (row: Row) => boolean) {
  const remaining = rows.filter(keep);
  return remaining.length < rows.length ? remaining : rows;
}

function sandboxHierarchy(
  value: { readonly detail: AccessibleSandboxDetail; readonly access: EffectiveAccess },
  hidden: Hidden,
) {
  const { detail } = value;
  const workspaces = filter<AccessibleSandboxDetail['workspaces'][number]>(
    detail.workspaces,
    (item) => !hidden(['workspace', item.id]),
  );
  return workspaces === detail.workspaces ? value : { ...value, detail: { ...detail, workspaces } };
}

function workspaceHierarchy(
  value: { readonly detail: AccessibleWorkspaceDetail; readonly access: EffectiveAccess },
  hidden: Hidden,
) {
  const { detail } = value;
  const agents = filter<AccessibleWorkspaceDetail['agents'][number]>(
    detail.agents,
    (item) => !hidden(['agent', item.id]),
  );
  const withdrawnWorktrees = new Set(
    detail.agents.filter((item) => hidden(['agent', item.id])).map((item) => item.worktree_id),
  );
  const worktrees = filter<AccessibleWorkspaceDetail['worktrees'][number]>(
    detail.worktrees,
    (item) =>
      !withdrawnWorktrees.has(item.id) && (!item.agent_id || !hidden(['agent', item.agent_id])),
  );
  return agents === detail.agents && worktrees === detail.worktrees
    ? value
    : { ...value, detail: { ...detail, agents, worktrees } };
}

export function personalNavigation(items: readonly NavigationSandbox[], hidden: Hidden) {
  const visible = filter(items, ({ sandbox }) => !hidden(['sandbox', sandbox.id]));
  const masked = visible.map((item) => {
    const workspaces = filter(item.workspaces, ({ id }) => !hidden(['workspace', id]));
    const summaries = filter(item.sandbox.workspaces, ({ id }) => !hidden(['workspace', id]));
    const projected = workspaces.map((workspace) => {
      const worktreeIds = new Set<string>();
      const agents = filter(workspace.agents, ({ id, worktreeId }) => {
        if (!hidden(['agent', id])) return true;
        worktreeIds.add(worktreeId);
        return false;
      });
      const worktrees = filter(
        workspace.worktrees,
        ({ id, agentId }) =>
          !worktreeIds.has(id) && (agentId === undefined || !hidden(['agent', agentId])),
      );
      return agents === workspace.agents && worktrees === workspace.worktrees
        ? workspace
        : { ...workspace, agents, worktrees };
    });
    if (
      summaries === item.sandbox.workspaces &&
      workspaces === item.workspaces &&
      projected.every((workspace, index) => workspace === workspaces[index])
    )
      return item;
    return {
      sandbox: { ...item.sandbox, workspaces: summaries },
      workspaces: projected,
    };
  });
  return masked.every((item, index) => item === visible[index]) ? visible : masked;
}

function sandboxes(value: Page<AccessibleSandboxSummary>, hidden: Hidden) {
  const items = filter(value.items, (item) => !hidden(['sandbox', item.id]));
  return items === value.items ? value : { ...value, items };
}

function agents(
  value: AgentPage & { readonly titles?: ReadonlyMap<string, string> },
  hidden: Hidden,
) {
  const items = filter(value.items, (item) => !hidden(['agent', item.agent_id]));
  const titles = value.titles;
  const visibleTitles = titles && filter([...titles], ([id]) => !hidden(['agent', id]));
  if (titles && visibleTitles && visibleTitles.length !== titles.size)
    return { ...value, items, titles: new Map(visibleTitles) };
  return items === value.items ? value : { ...value, items };
}

function adapter<Value>(project: (value: Value, hidden: Hidden) => unknown) {
  return (value: unknown, hidden: Hidden) => project(value as Value, hidden);
}

const projections: Partial<Record<string, ReturnType<typeof adapter>>> = {
  'sandbox-detail': adapter(sandboxHierarchy),
  'sandbox-hierarchy': adapter(sandboxHierarchy),
  'workspace-hierarchy': adapter(workspaceHierarchy),
  sandboxes: adapter(sandboxes),
  'shared-agents': adapter(agents),
  'agent-inventory': adapter(agents),
};

export function resourceProjection(key: readonly (string | number | boolean | null)[]) {
  const [family, id, parameter] = key;
  let point: ResourcePoint | undefined;
  let parent: ResourcePoint | undefined;
  if (typeof id === 'string') {
    if (family === 'sandbox-detail' || family === 'sandbox-hierarchy') point = ['sandbox', id];
    if (family === 'workspace-hierarchy') {
      point = ['workspace', id];
      if (typeof parameter === 'string') parent = ['sandbox', parameter];
    }
    if (family === 'agent-detail') point = ['agent', id];
    if (
      family === 'effective-access' &&
      typeof parameter === 'string' &&
      (id === 'sandbox' || id === 'workspace' || id === 'agent')
    )
      point = [id, parameter];
  }
  const filter = typeof family === 'string' ? projections[family] : undefined;
  return { point, parent, filter, checksCapabilities: family === 'effective-access' && !!point };
}

export function routeResourcePoint(route: AppRoute): ResourcePoint | undefined {
  switch (route.kind) {
    case 'sandbox':
      return ['sandbox', route.sandboxId];
    case 'workspace':
      return ['workspace', route.workspaceId];
    case 'agent':
      return ['agent', route.agentId];
  }
}
