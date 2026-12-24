import { selectAgentAction } from './agentActionDispatch';
import { useTreeFocus } from './useTreeFocus';
import { Presence } from '../ui/Presence';
import { useId } from 'react';
import { useTreeCollapse } from './useTreeCollapse';
import {
  sandboxChildrenAvailable,
  sandboxChildrenReadable,
  sandboxChildStatus,
  sandboxCheckpointCaptureHeld,
} from '../sandbox/lifecycle';
import { sandboxStatusPresentation } from '../vocabulary/sandboxStatus';
import { sandboxHasParkedRuntimeUpdate } from '../vocabulary/parkedRuntimeUpdate';
import { taskPresentation } from './taskPresentation';
import { toneDot } from '../ui/Badge';
import {
  IconBranchOutline16,
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconDataOutline16,
  IconFolderOpenOutline16,
} from '../ui/icons';
import { TreeRow } from './TreeRow';
import { Tree as NavigationTree } from '../ui/Tree';
import { agentActions, sandboxActions, workspaceActions } from './treeActions';
import { actionTargetContext, sandboxTreeActionLabels } from './treeActionLabels';
import { statusLabel, statusTone } from '../vocabulary/status';
import { taskActivityOrder } from './taskGroups';
import {
  activityLabel,
  agentListAction,
  agentSignal,
  stateMeta,
  treeChildrenId,
} from './treePresentation';
import { PersonalAgentTree } from './PersonalAgentTree';
import { DeletionProgressList } from './DeletionProgressList';
export { activityLabel } from './treePresentation';
import { useChannelFacts } from '../resources/useChannelFacts';
import { ChannelBadge, treeAgentIds } from './treeChannel';
import { useTreeCreation, CreationBadge } from './treeCreation';
import { agentDisplayTitle } from '../agent/presentation';
import {
  environmentGroupExpanded,
  environmentGroupKey,
  groupEnvironmentDirectories,
  sandboxFilterEmpty,
  sandboxNavigation,
} from './navigationStatuses';

import type { TreeProps } from './treeTypes';
export type { TreeAction, TreePermissions, TreeProps } from './treeTypes';

export function Tree({
  currentTask,
  selectedRetired,
  onShowAll,
  showAllRef,
  focusFallbackRef,
  restoreRowFocus = true,
  attention,
  showDeletionProgress = true,
  active = true,
  resourceClient,
  viewerId,
  view = 'sandbox',
  statusFilter = 'all',
  items,
  refreshError,
  lifecycleBusy = false,
  busySandboxIds,
  deletingSandboxIds,
  onViewDeletion,
  route,
  permissions,
  onNavigate,
  onAgentIntent,
  onAction,
}: TreeProps) {
  const {
    groups,
    visible: visibleItems,
    deleting: deletingItems,
  } = sandboxNavigation(
    items,
    ({ sandbox }) => sandbox,
    view === 'agent' ? 'all' : statusFilter,
    deletingSandboxIds,
    ({ sandbox, workspaces }) => {
      const current = workspaces.filter(({ status }) => status !== 'removed');
      return {
        empty:
          refreshError === undefined &&
          sandbox.lifecycle !== undefined &&
          !sandboxCheckpointCaptureHeld(sandbox) &&
          (sandbox.workspaces?.length ?? 0) === workspaces.length &&
          current.every(
            ({ status, agents }) =>
              status === 'ready' && agents.every(({ status }) => status === 'deleted'),
          ),
        failed: current.some(
          ({ status, agents }) =>
            status === 'failed' || agents.some(({ status }) => status === 'failed'),
        ),
      };
    },
  );
  const channelIds = treeAgentIds(visibleItems);
  const channelFacts = useChannelFacts(
    resourceClient,
    channelIds,
    active && refreshError === undefined,
    viewerId,
  );
  const creation = useTreeCreation(viewerId, visibleItems, active && !refreshError);
  const groupId = useId();
  const focus = useTreeFocus(active && restoreRowFocus, focusFallbackRef);
  const { isExpanded, toggle } = useTreeCollapse(viewerId);
  const actionLabels =
    view === 'sandbox' ? sandboxTreeActionLabels(groups, refreshError, currentTask) : undefined;

  const renderAgentRow = (
    sandbox: TreeProps['items'][number]['sandbox'],
    parentId: string,
    agent: TreeProps['items'][number]['workspaces'][number]['agents'][number],
    {
      sandboxBusy,
      parked,
      paused,
      directory,
    }: {
      sandboxBusy: boolean;
      parked: boolean;
      paused: boolean;
      directory?: string;
    },
  ) => {
    const effectiveStatus = sandboxChildStatus(sandbox, agent.status);
    const task = parked
      ? taskPresentation(agent, sandbox, refreshError ? 'stale' : 'fresh', currentTask)
      : undefined;
    const observation =
      task === undefined
        ? undefined
        : {
            label: task.label,
            tone: task.group === 'Needs attention' ? ('error' as const) : statusTone(agent.status),
          };
    const status = refreshError ? undefined : agent.status;
    return (
      <TreeRow
        key={agent.id}
        nodeId={`agent:${agent.id}`}
        parentId={parentId}
        level={parentId.startsWith('workspace:') ? 3 : 2}
        label={agentDisplayTitle(agent)}
        actionTargetLabel={actionLabels?.agents.get(agent.id)}
        icon={agentSignal(
          agentListAction(status, sandbox, task),
          observation?.label ?? statusLabel(effectiveStatus),
          32,
        )}
        route={{ kind: 'agent', agentId: agent.id }}
        selected={route.kind === 'agent' && route.agentId === agent.id}
        dimmed={paused}
        meta={stateMeta(
          effectiveStatus,
          <>
            {directory ? <span>{directory}</span> : null}
            <ChannelBadge id={agent.id} facts={channelFacts} />
            {creation.get(agent.id) === 'trigger' ||
            (creation.get(agent.id) === 'channel_bridge' &&
              !channelFacts.get(agent.id)?.has_history) ? (
              <CreationBadge id={agent.id} facts={creation} />
            ) : null}
            {Number.isFinite(taskActivityOrder(agent)) ? (
              <time dateTime={agent.taskActivityAt}>{activityLabel(agent.taskActivityAt!)}</time>
            ) : (
              <span>Task time unavailable</span>
            )}
          </>,
          observation,
        )}
        actions={agentActions(agent.status, permissions, {
          sandbox: agent.sandboxId === sandbox.id ? sandbox : undefined,
          viewerId,
          busy: sandboxBusy,
          stale: !!refreshError,
        })}
        onNavigate={onNavigate}
        onAction={(kind) =>
          selectAgentAction(
            kind,
            agent.id,
            onAction,
            agent.sandboxId === sandbox.id ? sandbox.id : undefined,
          )
        }
      />
    );
  };

  return (
    <div className="resource-tree" {...focus}>
      {showDeletionProgress ? (
        <DeletionProgressList
          sandboxes={deletingItems.map(({ sandbox }) => sandbox)}
          onViewStatus={(id) =>
            onViewDeletion ? onViewDeletion(id) : onNavigate({ kind: 'sandbox', sandboxId: id })
          }
        />
      ) : null}
      <Presence>
        {refreshError === undefined ? null : (
          <p className="resource-tree__notice" role="alert">
            {refreshError}
          </p>
        )}
      </Presence>
      {view === 'agent' ? (
        <PersonalAgentTree
          viewerId={viewerId}
          currentTask={currentTask}
          selectedRetired={selectedRetired}
          onShowAll={onShowAll}
          showAllRef={showAllRef}
          attention={attention}
          active={active}
          items={visibleItems}
          statusFilter={statusFilter}
          route={route}
          permissions={permissions}
          lifecycleBusy={lifecycleBusy}
          busySandboxIds={busySandboxIds}
          refreshError={refreshError}
          onNavigate={onNavigate}
          onAgentIntent={onAgentIntent}
          onAction={onAction}
        />
      ) : (
        groups.map((group) => {
          const groupNode = environmentGroupKey(group.id, statusFilter);
          const defaultExpanded = environmentGroupExpanded(group.id, statusFilter);
          const expanded = isExpanded(groupNode, defaultExpanded);
          const toggleRow = (node: string) => toggle(node, !node.startsWith('sandbox:'));
          const expandedKeys = new Set(
            group.items
              .flatMap(({ sandbox, workspaces }) => [
                `sandbox:${sandbox.id}`,
                ...workspaces.map(({ id }) => `workspace:${id}`),
              ])
              .filter((key) => isExpanded(key, !key.startsWith('sandbox:'))),
          );
          const selectedKey =
            route.kind === 'agent'
              ? `agent:${route.agentId}`
              : route.kind === 'workspace'
                ? `workspace:${route.workspaceId}`
                : route.kind === 'sandbox'
                  ? `sandbox:${route.sandboxId}`
                  : undefined;
          return (
            <section
              className="resource-tree__section"
              key={group.id}
              aria-label={`${group.label} sandboxes`}
            >
              <button
                type="button"
                className="resource-tree__heading"
                aria-label={`${expanded ? 'Collapse' : 'Expand'} ${group.label} sandboxes`}
                aria-expanded={expanded}
                aria-controls={`${groupId}-${group.id}`}
                onClick={() => toggle(groupNode, defaultExpanded)}
              >
                {expanded ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
                <span>{group.label}</span>
                <span className="resource-tree__count">{group.items.length}</span>
              </button>
              <div id={`${groupId}-${group.id}`} hidden={!expanded}>
                {expanded ? (
                  <NavigationTree
                    aria-label={`${group.label} sandboxes`}
                    expandedKeys={expandedKeys}
                    onExpandedChange={toggleRow}
                    selectedKey={selectedKey}
                  >
                    {group.items.map(({ sandbox, workspaces }) => {
                      const sandboxBusy = lifecycleBusy || busySandboxIds?.has(sandbox.id) === true;
                      const sandboxNode = `sandbox:${sandbox.id}`;
                      const sandboxChildrenId = treeChildrenId(groupId, 'sandbox', sandbox.id);
                      const childrenAvailable = sandboxChildrenReadable(sandbox);
                      const runtimeAvailable =
                        !sandboxBusy && !refreshError && sandboxChildrenAvailable(sandbox);
                      const sandboxExpanded = childrenAvailable && isExpanded(sandboxNode, false);
                      const presentation = sandboxStatusPresentation(sandbox);
                      const parked = sandboxHasParkedRuntimeUpdate(sandbox);
                      const paused = presentation.status === 'paused';
                      const directories = workspaces.filter(({ status }) => status !== 'removed');
                      const showDirectories = groupEnvironmentDirectories(directories);
                      return (
                        <TreeRow
                          key={sandbox.id}
                          nodeId={sandboxNode}
                          level={1}
                          label={sandbox.name}
                          actionTargetLabel={actionLabels?.sandboxes.get(sandbox.id)}
                          icon={<IconDataOutline16 />}
                          route={{ kind: 'sandbox', sandboxId: sandbox.id }}
                          selected={route.kind === 'sandbox' && route.sandboxId === sandbox.id}
                          expanded={childrenAvailable ? sandboxExpanded : undefined}
                          controlsId={childrenAvailable ? sandboxChildrenId : undefined}
                          reviving={presentation.status === 'reviving'}
                          meta={
                            <span className="tree-row__state" data-tone={presentation.tone}>
                              {/* A stale status draws no dot: it may no longer be true. */}
                              {refreshError === undefined ? toneDot(presentation.tone) : null}
                              {presentation.label}
                            </span>
                          }
                          actions={sandboxActions(
                            sandbox,
                            permissions,
                            refreshError !== undefined,
                            lifecycleBusy,
                            busySandboxIds?.has(sandbox.id) === true,
                          )}
                          onNavigate={onNavigate}
                          onToggle={childrenAvailable ? () => toggleRow(sandboxNode) : undefined}
                          onAction={(kind) =>
                            kind === 'new_agent'
                              ? onAction({
                                  kind,
                                  sandboxId: sandbox.id,
                                  sandboxLabel: sandbox.name,
                                })
                              : onAction({
                                  kind: kind as
                                    | 'new_workspace'
                                    | 'pause_sandbox'
                                    | 'revive_sandbox'
                                    | 'delete_sandbox',
                                  sandboxId: sandbox.id,
                                })
                          }
                        >
                          {childrenAvailable
                            ? directories.flatMap((workspace) => {
                                const agents = workspace.agents.filter(
                                  ({ status }) => status !== 'deleted',
                                );
                                if (!showDirectories && workspace.status === 'ready') {
                                  return agents.map((agent) =>
                                    renderAgentRow(sandbox, sandboxNode, agent, {
                                      sandboxBusy,
                                      parked,
                                      paused,
                                      directory:
                                        workspace.path === '/home/cma/workspace'
                                          ? undefined
                                          : workspace.name,
                                    }),
                                  );
                                }
                                const workspaceNode = `workspace:${workspace.id}`;
                                const workspaceChildrenId = treeChildrenId(
                                  groupId,
                                  'workspace',
                                  workspace.id,
                                );
                                const workspaceReady = workspace.status === 'ready';
                                const workspaceFailed = workspace.status === 'failed';
                                const workspaceLabel = workspace.path || workspace.name;
                                const workspaceActionTarget = actionLabels?.workspaces.get(
                                  workspace.id,
                                );
                                const workspaceExpanded =
                                  workspaceReady && isExpanded(workspaceNode);
                                return (
                                  <TreeRow
                                    key={workspace.id}
                                    nodeId={workspaceNode}
                                    parentId={sandboxNode}
                                    level={2}
                                    route={
                                      workspaceFailed
                                        ? { kind: 'workspace', workspaceId: workspace.id }
                                        : undefined
                                    }
                                    selected={
                                      workspaceFailed &&
                                      route.kind === 'workspace' &&
                                      route.workspaceId === workspace.id
                                    }
                                    label={workspaceLabel}
                                    actionTargetLabel={workspaceActionTarget}
                                    disambiguationContext={actionTargetContext(
                                      workspaceLabel,
                                      workspaceActionTarget,
                                    )}
                                    icon={
                                      workspace.source.type === 'git_repository' ? (
                                        <IconBranchOutline16 />
                                      ) : (
                                        <IconFolderOpenOutline16 />
                                      )
                                    }
                                    meta={
                                      workspaceReady
                                        ? undefined
                                        : statusLabel(sandboxChildStatus(sandbox, workspace.status))
                                    }
                                    expanded={workspaceReady ? workspaceExpanded : undefined}
                                    controlsId={workspaceReady ? workspaceChildrenId : undefined}
                                    actions={workspaceActions(
                                      workspace,
                                      permissions,
                                      sandboxBusy,
                                      runtimeAvailable,
                                      sandbox,
                                      refreshError !== undefined,
                                    )}
                                    onNavigate={onNavigate}
                                    onToggle={
                                      workspaceReady ? () => toggle(workspaceNode) : undefined
                                    }
                                    onAction={(kind) =>
                                      kind === 'new_agent'
                                        ? onAction({
                                            kind,
                                            workspaceId: workspace.id,
                                            workspaceLabel: workspace.name,
                                          })
                                        : onAction({
                                            kind: 'remove_workspace',
                                            workspaceId: workspace.id,
                                          })
                                    }
                                  >
                                    {workspaceReady
                                      ? agents.map((agent) =>
                                          renderAgentRow(sandbox, workspaceNode, agent, {
                                            sandboxBusy,
                                            parked,
                                            paused,
                                          }),
                                        )
                                      : undefined}
                                  </TreeRow>
                                );
                              })
                            : undefined}
                        </TreeRow>
                      );
                    })}
                  </NavigationTree>
                ) : null}
              </div>
            </section>
          );
        })
      )}
      {view === 'sandbox' &&
      visibleItems.length === 0 &&
      (statusFilter !== 'all' || deletingItems.length === 0) ? (
        <p className="resource-tree__empty">
          {statusFilter === 'all' ? 'No environments' : sandboxFilterEmpty(statusFilter)}
        </p>
      ) : null}
    </div>
  );
}
