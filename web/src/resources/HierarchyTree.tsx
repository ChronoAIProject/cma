import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useEffect, useId } from 'react';
import { runtimeUpdate, sandboxLifecycle } from '../api/rest/hierarchy';
import type {
  AccessibleSandboxDetail,
  AccessibleSandboxSummary,
  AccessibleWorkspaceSummary,
} from '@cma/client';
import type { AppRoute } from '../routing/routes';
import { TreeRow } from '../shell/TreeRow';
import { stateMeta } from '../shell/treePresentation';
import { IconAgentPresetOutline16, IconDataOutline16, IconFolderOpenOutline16 } from '../ui/icons';
import type { ResourceViewsClient } from './client';
import type { AccessSummaryState } from './accessSummary';
import { ResourceAccessSummary } from './ResourceAccessSummary';
import { useSandboxHierarchy, useWorkspaceHierarchy } from '../data/resourceAccess';
import { useChannelFacts } from './useChannelFacts';
import { channelLabel } from './channelLabels';
import { sandboxStatusPresentation, type SandboxStatusObservation } from '../sandbox/presentation';
import { sandboxChildStatus } from '../sandbox/lifecycle';
import { groupEnvironmentDirectories } from '../shell/navigationStatuses';
import type { SandboxLifecycle } from '../api/types';

export function accessibleSandboxObservation(
  sandbox: AccessibleSandboxSummary | AccessibleSandboxDetail,
): SandboxStatusObservation & { readonly id: string; readonly lifecycle?: SandboxLifecycle } {
  return sandbox.access === 'shared'
    ? { id: sandbox.id, status: sandbox.status }
    : {
        id: sandbox.id,
        status: sandbox.status,
        lifecycle: sandboxLifecycle(sandbox.lifecycle),
        runtimeUpdate:
          sandbox.runtime_update === undefined ? undefined : runtimeUpdate(sandbox.runtime_update),
      };
}

export interface TreeExpansion {
  readonly isExpanded: (id: string, defaultExpanded?: boolean) => boolean;
  readonly toggle: (id: string, defaultExpanded?: boolean) => void;
  readonly collapse: (id: string) => void;
}

interface BranchProps {
  readonly expansion: TreeExpansion;
  readonly client: ResourceViewsClient;
  readonly route: AppRoute;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onAccessChanged: () => void;
}

/** Same rows as Personal, populated only by the authorized hierarchy projection. */
export function SandboxBranch({
  client,
  expansion,
  sandbox,
  accessSummary,
  route,
  onNavigate,
  onAccessChanged,
  registerWorkspaces,
}: BranchProps & {
  readonly sandbox: AccessibleSandboxSummary;
  readonly accessSummary?: AccessSummaryState;
  readonly registerWorkspaces: (sandboxId: string, keys: readonly string[]) => () => void;
}) {
  const childrenId = useId();
  const node = `sandbox:${sandbox.id}`;
  const { status, label, tone } = sandboxStatusPresentation(accessibleSandboxObservation(sandbox));
  const open = expansion.isExpanded(node, false);
  const collapse = expansion.collapse;
  const accessChanged = useCallback(() => {
    collapse(node);
    onAccessChanged();
  }, [collapse, node, onAccessChanged]);
  const current = useSandboxHierarchy(client, sandbox.id, accessChanged, open);
  const workspaces =
    current.state.status === 'ready' ? current.state.value.detail.workspaces : undefined;

  const directories = workspaces?.filter(({ status }) => status !== 'removed');
  const grouped = groupEnvironmentDirectories(directories?.map(() => ({})) ?? []);
  useEffect(() => {
    const keys = workspaces?.flatMap(({ id, status }) =>
      status === 'removed' ? [] : [`workspace:${id}`],
    );
    if (keys?.length) return registerWorkspaces(sandbox.id, keys);
  }, [registerWorkspaces, sandbox.id, workspaces]);

  return (
    <TreeRow
      nodeId={node}
      level={1}
      label={sandbox.name}
      icon={<IconDataOutline16 />}
      route={{ kind: 'sandbox', sandboxId: sandbox.id }}
      selected={route.kind === 'sandbox' && route.sandboxId === sandbox.id}
      expanded={open}
      controlsId={childrenId}
      reviving={status === 'reviving'}
      meta={stateMeta(
        status,
        <>
          <ResourceAccessSummary compact value={accessSummary} />
        </>,
        { label, tone },
      )}
      onNavigate={onNavigate}
      onToggle={() => expansion.toggle(node, false)}
      branchNotice={hierarchyNotice(current.state, 'Workspaces', workspaces?.length)}
    >
      {directories?.map((workspace) => (
        <WorkspaceTreeBranch
          key={workspace.id}
          client={client}
          workspace={workspace}
          grouped={grouped || workspace.status !== 'ready'}
          sandbox={sandbox}
          route={route}
          onNavigate={onNavigate}
          onAccessChanged={current.reload}
          expansion={expansion}
        />
      ))}
    </TreeRow>
  );
}

function WorkspaceTreeBranch({
  client,
  expansion,
  workspace,
  grouped,
  sandbox,
  route,
  onNavigate,
  onAccessChanged,
}: BranchProps & {
  readonly workspace: AccessibleWorkspaceSummary;
  readonly grouped: boolean;
  readonly sandbox: AccessibleSandboxSummary;
}) {
  const { id, name, status } = workspace;
  const childrenId = useId();
  const node = `workspace:${id}`;
  const open = expansion.isExpanded(node);
  const hasDisclosure = grouped || !open;
  const collapse = expansion.collapse;
  const accessChanged = useCallback(() => {
    collapse(node);
    onAccessChanged();
  }, [collapse, node, onAccessChanged]);
  const current = useWorkspaceHierarchy(client, id, sandbox.id, accessChanged, open);
  const agents = current.state.status === 'ready' ? current.state.value.detail.agents : undefined;
  const channelFacts = useChannelFacts(
    client,
    agents?.map((agent) => agent.id) ?? [],
    agents !== undefined,
  );
  const rows = agents
    ?.filter((agent) => agent.status !== 'deleted')
    .map((agent) => (
      <TreeRow
        key={agent.id}
        nodeId={`agent:${agent.id}`}
        parentId={grouped ? node : `sandbox:${sandbox.id}`}
        level={grouped ? 3 : 2}
        label={agent.title?.trim() || 'Untitled agent'}
        icon={<IconAgentPresetOutline16 />}
        route={{ kind: 'agent', agentId: agent.id }}
        selected={route.kind === 'agent' && route.agentId === agent.id}
        meta={stateMeta(
          sandboxChildStatus(accessibleSandboxObservation(sandbox), agent.status),
          <>
            {!grouped &&
            current.state.status === 'ready' &&
            'path' in current.state.value.detail &&
            current.state.value.detail.path !== '/home/cma/workspace' ? (
              <span>{name}</span>
            ) : null}
            {channelFacts.get(agent.id)?.has_history ? (
              <span>{channelLabel(channelFacts.get(agent.id))}</span>
            ) : null}
          </>,
        )}
        onNavigate={onNavigate}
      />
    ));
  const notice = hierarchyNotice(current.state, 'Agents', agents?.length);
  if (!grouped && open && notice === null) return rows;
  return (
    <TreeRow
      nodeId={node}
      parentId={`sandbox:${sandbox.id}`}
      level={2}
      label={name}
      icon={<IconFolderOpenOutline16 />}
      route={{ kind: 'workspace', workspaceId: id }}
      selected={route.kind === 'workspace' && route.workspaceId === id}
      expanded={hasDisclosure ? open : undefined}
      controlsId={hasDisclosure ? childrenId : undefined}
      meta={
        status === 'ready'
          ? undefined
          : stateMeta(sandboxChildStatus(accessibleSandboxObservation(sandbox), status))
      }
      onNavigate={onNavigate}
      onToggle={hasDisclosure ? () => expansion.toggle(node) : undefined}
      branchNotice={notice}
    >
      {hasDisclosure ? (rows ?? []) : undefined}
    </TreeRow>
  );
}

function hierarchyNotice(
  state:
    | { readonly status: 'loading' | 'ready' }
    | { readonly status: 'error'; readonly message: string },
  label: 'Workspaces' | 'Agents',
  count: number | undefined,
) {
  if (state.status === 'loading')
    return (
      <AsyncStatus as="p" live="polite" className="resource-tree__notice">
        Loading {label}
      </AsyncStatus>
    );
  if (state.status === 'error')
    return (
      <p className="resource-tree__notice" role="alert">
        {state.message}
      </p>
    );
  return count === 0 ? <p className="resource-tree__empty">No authorized {label}</p> : null;
}
