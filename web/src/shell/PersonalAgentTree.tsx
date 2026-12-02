import { selectAgentAction } from './agentActionDispatch';
import { RuntimeAttentionDisclosure } from './RuntimeAttentionDisclosure';
import { runtimeAttention } from './runtimeAttention';
import { Button } from '../ui/Button';
import { useEffect, useMemo } from 'react';
import {
  TASK_GROUPS,
  taskGroup,
  taskTime,
  taskColor,
  runningTaskTime,
  taskActivityOrder,
} from './taskGroups';
import { useTaskClock } from './useTaskClock';
import type { TreeProps } from './Tree';
import { TreeRow } from './TreeRow';
import { agentActions } from './treeActions';
import { agentListAction, agentSignal, keyboardNavigation } from './treePresentation';
import { taskPresentation } from './taskPresentation';
import { IconDataOutline16 } from '../ui/icons';
import { taskTitle } from './taskTitle';
import { duplicateActionTargetLabels } from './treeActionLabels';
import type { AgentDetail, AgentSummary, SandboxDetail } from '../api/types';
import { setupEnvironmentRoute, SETUP_ENVIRONMENT_NOTICE } from '../agent/setupEnvironment';
import { navigationStatuses } from './navigationStatuses';
import { RovingTree, selectedTreeKey } from './roving/RovingTree';
import { uniqueKeys } from './roving/environmentRows';

interface AgentCard {
  readonly sandbox: SandboxDetail;
  readonly agent: AgentSummary;
}

/** Flat navigation keeps each Agent's parent only for status and action eligibility. */
function agentCards(items: TreeProps['items']): readonly AgentCard[] {
  const cards = items
    .flatMap(({ sandbox, workspaces }) =>
      workspaces
        .filter((workspace) => workspace.status !== 'removed')
        .flatMap((workspace) => workspace.agents)
        .map((agent) => ({ sandbox, agent })),
    )
    .sort(
      (a, b) =>
        taskActivityOrder(b.agent) - taskActivityOrder(a.agent) ||
        a.agent.id.localeCompare(b.agent.id),
    );
  return uniqueKeys(cards, ({ agent }) => agent.id);
}

function agentCardTitle(agent: AgentSummary): string {
  return agent.status === 'starting'
    ? agent.ownerTitle?.trim() || agent.title?.trim() || 'New agent'
    : taskTitle(agent);
}

/** Agent view uses the same authorized hierarchy and parent lifecycle barriers. */
export function PersonalAgentTree({
  currentTask,
  selectedRetired,
  onShowAll,
  showAllRef,
  attention,
  viewerId,
  active,
  items,
  statusFilter,
  route,
  permissions,
  lifecycleBusy,
  busySandboxIds,
  refreshError,
  onNavigate,
  onAgentIntent,
  onAction,
}: Pick<
  TreeProps,
  | 'currentTask'
  | 'selectedRetired'
  | 'onShowAll'
  | 'showAllRef'
  | 'attention'
  | 'viewerId'
  | 'items'
  | 'active'
  | 'statusFilter'
  | 'route'
  | 'permissions'
  | 'lifecycleBusy'
  | 'busySandboxIds'
  | 'refreshError'
  | 'onNavigate'
  | 'onAgentIntent'
  | 'onAction'
>) {
  const allCards = useMemo(
    () =>
      agentCards(items).flatMap((card) => {
        const presentation = taskPresentation(
          card.agent,
          card.sandbox,
          refreshError === undefined ? 'fresh' : 'stale',
          currentTask,
        );
        return presentation ? [{ ...card, presentation }] : [];
      }),
    [items, refreshError, currentTask],
  );
  const cards = useMemo(
    () =>
      statusFilter && statusFilter !== 'all'
        ? allCards.filter(({ presentation }) => presentation.status === statusFilter)
        : allCards,
    [allCards, statusFilter],
  );
  const actionTargetLabels = useMemo(
    () =>
      duplicateActionTargetLabels(
        allCards.map(({ agent, presentation }) => ({
          id: agent.id,
          label: agentCardTitle(agent),
          context: [presentation.label, presentation.parentNotice],
        })),
      ),
    [allCards],
  );
  const listPrefetchAgent =
    active && route.kind !== 'agent' && refreshError === undefined ? cards[0]?.agent.id : undefined;
  useEffect(() => {
    if (listPrefetchAgent === undefined || onAgentIntent === undefined) return;
    onAgentIntent(listPrefetchAgent, true);
    return () => onAgentIntent(listPrefetchAgent, false);
  }, [listPrefetchAgent, onAgentIntent]);
  const now = useTaskClock(
    cards
      .filter(({ presentation }) => presentation.showRunningTime)
      .flatMap(({ agent }) => (agent.taskStartedAt ? [agent.taskStartedAt] : [])),
  );
  const observedAttention = attention ?? runtimeAttention({ status: 'ready', items, refreshError });
  const failedIds = new Set(observedAttention.failedSandboxes.map((sandbox) => sandbox.sandboxId));
  const collapsedCards = cards.filter(
    ({ sandbox, presentation, agent }) =>
      agent.id !== selectedRetired?.id &&
      failedIds.has(sandbox.id) &&
      presentation.group === 'Needs attention' &&
      presentation.status !== 'failed' &&
      presentation.status !== 'waiting_approval',
  );
  const normalCards = cards.filter(
    (card) => !collapsedCards.includes(card) && card.agent.id !== selectedRetired?.id,
  );
  const filterLabel = navigationStatuses('agent').find(
    (option) => option.value === statusFilter,
  )?.label;
  const matchCount = normalCards.length + collapsedCards.length;
  const filterStatus =
    active && refreshError === undefined && filterLabel && statusFilter !== 'all'
      ? `${filterLabel}: ${String(matchCount)} matching ${matchCount === 1 ? 'agent' : 'agents'}.`
      : '';
  const groups = TASK_GROUPS.map((heading) => ({
    heading,
    rows: normalCards.filter(
      ({ presentation, agent }) =>
        (presentation.group ?? taskGroup(presentation.status, agent.taskActivityAt, now)) ===
        heading,
    ),
  })).filter(({ rows }) => rows.length > 0);
  const renderCard = ({ sandbox, agent, presentation }: (typeof cards)[number]) => {
    const title = agentCardTitle(agent);
    const setupRoute = setupEnvironmentRoute(
      agent.status,
      agent.sandboxId,
      viewerId,
      permissions.deleteSandbox,
      { sandbox, stale: refreshError !== undefined },
    );
    const { status, label, parentNotice, showRunningTime } = presentation;
    const environmentNotice =
      parentNotice !== undefined || presentation.group === 'Status unavailable';
    const ready = status === 'starting' || status === 'not_started';
    const displayedTime =
      environmentNotice || status === 'not_started'
        ? ''
        : showRunningTime
          ? runningTaskTime(agent.taskStartedAt, now)
          : taskTime(agent.taskActivityAt, now);
    return (
      <TreeRow
        key={agent.id}
        nodeId={`agent:${agent.id}`}
        level={1}
        label={title}
        accessibleLabel={`${title}, ${label}${parentNotice && parentNotice !== label ? `, ${parentNotice}` : ''}${displayedTime ? `, ${displayedTime}` : ''}`}
        actionTargetLabel={actionTargetLabels.get(agent.id)}
        layout={environmentNotice ? 'stacked' : 'line'}
        icon={agentSignal(
          agentListAction(agent.status, sandbox, presentation),
          label,
          16,
          sandbox.color ?? taskColor(agent.id),
        )}
        route={{ kind: 'agent', agentId: agent.id }}
        selected={route.kind === 'agent' && route.agentId === agent.id}
        dimmed={sandbox.status === 'paused'}
        meta={
          <>
            {environmentNotice ? (
              <span className="task-environment-notice">
                {label}
                {parentNotice && parentNotice !== label ? ` · ${parentNotice}` : ''}
              </span>
            ) : (
              <span className={ready ? 'task-ready' : undefined}>{label}</span>
            )}
            {environmentNotice || ready ? null : showRunningTime ? (
              <span className="task-running">
                <span aria-hidden="true" className="task-running__dot" />
                <span className="task-running__time">{displayedTime}</span>
              </span>
            ) : !Number.isFinite(taskActivityOrder(agent)) ? (
              <span>Task time unavailable</span>
            ) : (
              <time dateTime={agent.taskActivityAt}>{taskTime(agent.taskActivityAt, now)}</time>
            )}
          </>
        }
        actions={[
          ...agentActions(agent.status, permissions, {
            sandbox: agent.sandboxId === sandbox.id ? sandbox : undefined,
            viewerId,
            busy: lifecycleBusy || busySandboxIds?.has(sandbox.id),
            stale: refreshError !== undefined,
          }),
          ...(setupRoute || environmentNotice
            ? [
                {
                  id: 'view_environment',
                  label: setupRoute ? 'Review environment' : 'View environment',
                  reason: setupRoute ? SETUP_ENVIRONMENT_NOTICE : undefined,
                  icon: <IconDataOutline16 />,
                },
              ]
            : []),
        ]}
        onNavigate={onNavigate}
        onIntentStart={() => onAgentIntent?.(agent.id, true)}
        onIntentEnd={() => onAgentIntent?.(agent.id, false)}
        onAction={(kind) =>
          kind === 'view_environment'
            ? onNavigate({ kind: 'sandbox', sandboxId: sandbox.id })
            : selectAgentAction(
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
    <>
      <p className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {filterStatus}
      </p>
      <div className="agent-navigation">
        <RuntimeAttentionDisclosure
          attention={observedAttention}
          revealAgents={statusFilter === 'needs_attention'}
          selectedSandboxId={route.kind === 'sandbox' ? route.sandboxId : undefined}
          selectedAgentId={route.kind === 'agent' ? route.agentId : undefined}
          onSelect={(sandboxId) => onNavigate({ kind: 'sandbox', sandboxId })}
          renderAgents={(sandboxId) => {
            const rows = collapsedCards.filter((card) => card.sandbox.id === sandboxId);
            return rows.length === 0 ? null : (
              <div
                role="tree"
                aria-label="Agents with unavailable environments"
                onKeyDown={keyboardNavigation}
              >
                {rows.map(renderCard)}
              </div>
            );
          }}
        />
        <RovingTree
          label="Personal Agents"
          active={active}
          selectedKey={selectedTreeKey(route)}
          items={[
            ...groups.flatMap(({ rows }) =>
              rows.map(({ agent }) => ({ key: `agent:${agent.id}` })),
            ),
            ...(selectedRetired ? [{ key: `agent:${selectedRetired.id}` }] : []),
          ]}
        >
          {groups.map(({ heading, rows }) => (
            <div role="group" aria-label={heading} key={heading}>
              <p className="task-group__heading" aria-hidden="true">
                {heading}
              </p>
              {rows.map(renderCard)}
            </div>
          ))}
          {selectedRetired ? (
            <RetiredAgentRow detail={selectedRetired} onNavigate={onNavigate} />
          ) : null}
          {normalCards.length === 0 && !selectedRetired ? (
            <p className="resource-tree__empty">
              {statusFilter && statusFilter !== 'all'
                ? 'No agents match these filters.'
                : 'No agents to show.'}
            </p>
          ) : null}
        </RovingTree>
        {normalCards.length === 0 && collapsedCards.length === 0 ? (
          <>
            {selectedRetired ? (
              <p className="resource-tree__empty">No other agents to show.</p>
            ) : null}
            {statusFilter && statusFilter !== 'all' && onShowAll ? (
              <Button ref={showAllRef} size="sm" onClick={onShowAll}>
                Show all
              </Button>
            ) : null}
          </>
        ) : null}
      </div>
    </>
  );
}

export function RetiredAgentRow({
  detail,
  onNavigate,
}: {
  readonly detail: AgentDetail;
  readonly onNavigate: TreeProps['onNavigate'];
}) {
  return (
    <div role="group" aria-label="Retired">
      <p className="task-group__heading" aria-hidden="true">
        Retired
      </p>
      <TreeRow
        nodeId={`agent:${detail.id}`}
        level={1}
        label={taskTitle(detail)}
        accessibleLabel={`${taskTitle(detail)}, Retired`}
        icon={agentSignal('rest', 'Retired', 16)}
        route={{ kind: 'agent', agentId: detail.id }}
        selected
        meta={<span>Shown because you’re viewing it.</span>}
        onNavigate={onNavigate}
      />
    </div>
  );
}
