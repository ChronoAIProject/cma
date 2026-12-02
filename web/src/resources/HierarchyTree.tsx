import { useCallback, useId, useMemo } from 'react';
import {
  ApiError,
  type AccessibleSandboxDetail,
  type AccessibleSandboxSummary,
  type AccessibleWorkspaceSummary,
} from '@cma/client';
import { runtimeUpdate, sandboxLifecycle } from '../api/rest/hierarchy';
import type { AppRoute } from '../routing/routes';
import { TreeRow } from '../shell/TreeRow';
import { stateMeta } from '../shell/treePresentation';
import { IconAgentPresetOutline16, IconDataOutline16, IconFolderOpenOutline16 } from '../ui/icons';
import { resourceCount } from '../vocabulary/count';
import type { ResourceViewsClient } from './client';
import type { AccessSummaryState } from './accessSummary';
import { ResourceAccessSummary } from './ResourceAccessSummary';
import { loadSandbox, loadWorkspace } from './loadHierarchy';
import { useAuthorizedRead } from './useAuthorizedRead';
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

function denied(error: unknown, signal: AbortSignal) {
  return (
    !signal.aborted && error instanceof ApiError && [401, 403, 404, 409].includes(error.status)
  );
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
}: BranchProps & {
  readonly sandbox: AccessibleSandboxSummary;
  readonly accessSummary?: AccessSummaryState;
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
  return (
    <div className="resource-tree__branch">
      <TreeRow
        nodeId={`sandbox:${sandbox.id}`}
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
      />
      <div id={childrenId} hidden={!open}>
        {open ? (
          <SandboxChildren
            client={client}
            sandbox={sandbox}
            route={route}
            onNavigate={onNavigate}
            onAccessChanged={accessChanged}
            expansion={expansion}
          />
        ) : null}
      </div>
    </div>
  );
}

function SandboxChildren({
  client,
  expansion,
  sandbox,
  route,
  onNavigate,
  onAccessChanged,
}: BranchProps & {
  readonly sandbox: AccessibleSandboxSummary;
}) {
  const { id } = sandbox;
  const read = useMemo(
    () => async (signal: AbortSignal) => {
      try {
        return await loadSandbox(client, id, signal);
      } catch (error) {
        if (denied(error, signal)) onAccessChanged();
        throw error;
      }
    },
    [client, id, onAccessChanged],
  );
  const current = useAuthorizedRead(read);
  if (current.state.status === 'loading')
    return (
      <p className="resource-tree__notice" role="status">
        Loading Workspaces
      </p>
    );
  if (current.state.status === 'error')
    return (
      <p className="resource-tree__notice" role="alert">
        {current.state.message}
      </p>
    );
  return (
    <div role="group">
      {current.state.value.detail.workspaces.map((workspace) => (
        <WorkspaceTreeBranch
          key={workspace.id}
          client={client}
          id={workspace.id}
          sandbox={sandbox}
          name={workspace.name}
          status={workspace.status}
          route={route}
          onNavigate={onNavigate}
          onAccessChanged={current.reload}
          expansion={expansion}
        />
      ))}
      {current.state.value.detail.workspaces.length === 0 ? (
        <p className="resource-tree__empty">No authorized Workspaces</p>
      ) : null}
    </div>
  );
}

function WorkspaceTreeBranch({
  client,
  expansion,
  id,
  sandbox,
  name,
  status,
  route,
  onNavigate,
  onAccessChanged,
}: BranchProps & {
  readonly id: string;
  readonly sandbox: AccessibleSandboxSummary;
  readonly name: string;
  readonly status: AccessibleWorkspaceSummary['status'];
}) {
  const childrenId = useId();
  const node = `workspace:${id}`;
  const open = !expansion.collapsed.has(node);
  const collapse = expansion.collapse;
  const accessChanged = useCallback(() => {
    collapse(node);
    onAccessChanged();
  }, [collapse, node, onAccessChanged]);
  return (
    <div className="resource-tree__branch">
      <TreeRow
        nodeId={`workspace:${id}`}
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
      />
      <div id={childrenId} hidden={!open}>
        {open ? (
          <WorkspaceChildren
            client={client}
            id={id}
            sandbox={sandbox}
            route={route}
            onNavigate={onNavigate}
            onAccessChanged={accessChanged}
          />
        ) : null}
      </div>
    </div>
  );
}

function WorkspaceChildren({
  client,
  id,
  sandbox,
  route,
  onNavigate,
  onAccessChanged,
}: Omit<BranchProps, 'expansion'> & {
  readonly id: string;
  readonly sandbox: AccessibleSandboxSummary;
}) {
  const sandboxId = sandbox.id;
  const read = useMemo(
    () => async (signal: AbortSignal) => {
      try {
        return await loadWorkspace(client, id, signal, sandboxId);
      } catch (error) {
        if (denied(error, signal)) onAccessChanged();
        throw error;
      }
    },
    [client, id, sandboxId, onAccessChanged],
  );
  const current = useAuthorizedRead(read);
  const channelFacts = useChannelFacts(
    client,
    current.state.status === 'ready'
      ? current.state.value.detail.agents.map((agent) => agent.id)
      : [],
    current.state.status === 'ready',
  );
  if (current.state.status === 'loading')
    return (
      <p className="resource-tree__notice" role="status">
        Loading Agents
      </p>
    );
  if (current.state.status === 'error')
    return (
      <p className="resource-tree__notice" role="alert">
        {current.state.message}
      </p>
    );
  return (
    <div role="group">
      {current.state.value.detail.agents
        .filter((agent) => agent.status !== 'deleted')
        .map((agent) => (
          <TreeRow
            key={agent.id}
            nodeId={`agent:${agent.id}`}
            parentId={`workspace:${id}`}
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
      {current.state.value.detail.agents.length === 0 ? (
        <p className="resource-tree__empty">No authorized Agents</p>
      ) : null}
    </div>
  );
}
