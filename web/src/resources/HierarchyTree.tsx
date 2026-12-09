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
import { resourceCount } from '../vocabulary/count';
import type { ResourceViewsClient } from './client';
import type { AccessSummaryState } from './accessSummary';
import { ResourceAccessSummary } from './ResourceAccessSummary';
import { useSandboxHierarchy, useWorkspaceHierarchy } from '../data/resourceAccess';
import { useChannelFacts } from './useChannelFacts';
import { channelLabel } from './channelLabels';
import { sandboxStatusPresentation, type SandboxStatusObservation } from '../sandbox/presentation';
import { sandboxChildStatus } from '../sandbox/lifecycle';

export function accessibleSandboxObservation(
  sandbox: AccessibleSandboxSummary | AccessibleSandboxDetail,
): SandboxStatusObservation & { readonly id: string } {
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
  readonly collapsed: ReadonlySet<string>;
  readonly toggle: (id: string) => void;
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
  const { status } = sandboxStatusPresentation(accessibleSandboxObservation(sandbox));
  const open = !expansion.collapsed.has(node);
  const collapse = expansion.collapse;
  const accessChanged = useCallback(() => {
    collapse(node);
    onAccessChanged();
  }, [collapse, node, onAccessChanged]);
  const current = useSandboxHierarchy(client, sandbox.id, accessChanged, open);
  const workspaces =
    current.state.status === 'ready' ? current.state.value.detail.workspaces : undefined;

  useEffect(() => {
    if (!workspaces?.length) return;
    return registerWorkspaces(
      sandbox.id,
      workspaces.map(({ id }) => `workspace:${id}`),
    );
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
          <span>{resourceCount(sandbox.agent_count, 'Agent')}</span>
          <ResourceAccessSummary compact value={accessSummary} />
        </>,
      )}
      onNavigate={onNavigate}
      onToggle={() => expansion.toggle(node)}
      branchNotice={hierarchyNotice(current.state, 'Workspaces', workspaces?.length)}
    >
      {workspaces?.map((workspace) => (
        <WorkspaceTreeBranch
          key={workspace.id}
          client={client}
          workspace={workspace}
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
  sandbox,
  route,
  onNavigate,
  onAccessChanged,
}: BranchProps & {
  readonly workspace: AccessibleWorkspaceSummary;
  readonly sandbox: AccessibleSandboxSummary;
}) {
  const { id, name, status } = workspace;
  const childrenId = useId();
  const node = `workspace:${id}`;
  const open = !expansion.collapsed.has(node);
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
  return (
    <TreeRow
      nodeId={node}
      parentId={`sandbox:${sandbox.id}`}
      level={2}
      label={name}
      icon={<IconFolderOpenOutline16 />}
      route={{ kind: 'workspace', workspaceId: id }}
      selected={route.kind === 'workspace' && route.workspaceId === id}
      expanded={open}
      controlsId={childrenId}
      meta={stateMeta(sandboxChildStatus(accessibleSandboxObservation(sandbox), status))}
      onNavigate={onNavigate}
      onToggle={() => expansion.toggle(node)}
      branchNotice={hierarchyNotice(current.state, 'Agents', agents?.length)}
    >
      {agents
        ?.filter((agent) => agent.status !== 'deleted')
        .map((agent) => (
          <TreeRow
            key={agent.id}
            nodeId={`agent:${agent.id}`}
            parentId={node}
            level={3}
            label={agent.title?.trim() || 'Untitled agent'}
            icon={<IconAgentPresetOutline16 />}
            route={{ kind: 'agent', agentId: agent.id }}
            selected={route.kind === 'agent' && route.agentId === agent.id}
            meta={stateMeta(
              sandboxChildStatus(accessibleSandboxObservation(sandbox), agent.status),
              <span>{channelLabel(channelFacts.get(agent.id))}</span>,
            )}
            onNavigate={onNavigate}
          />
        ))}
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
