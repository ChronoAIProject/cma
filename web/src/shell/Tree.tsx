import { Presence } from '../ui/Presence';
import { useId, useRef } from 'react';
import { canRecoverFocusWithin, isFocusAvailable } from '../ui/plate';
import { useTreeCollapse } from './useTreeCollapse';
import { sandboxTreeActionLabels } from './treeActionLabels';
import { useTreeCreation } from './treeCreation';
import { PersonalAgentTree } from './PersonalAgentTree';
import { DeletionProgressList } from './DeletionProgressList';
import { EnvironmentTree } from './roving/EnvironmentTree';
export { activityLabel } from './treePresentation';
import { useChannelFacts } from '../resources/useChannelFacts';
import { treeAgentIds } from './treeChannel';
import { sandboxNavigation } from './navigationStatuses';

import type { TreeProps } from './treeTypes';
export type { TreeAction, TreePermissions, TreeProps } from './treeTypes';

export function Tree({
  currentTask,
  selectedRetired,
  onShowAll,
  showAllRef,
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
  );
  const facts = useTreeCreation(viewerId, visibleItems, active && refreshError === undefined);
  const channelIds = treeAgentIds(visibleItems);
  const channelFacts = useChannelFacts(
    resourceClient,
    channelIds,
    active && refreshError === undefined,
    viewerId,
  );
  const groupId = useId();
  const rootRef = useRef<HTMLDivElement>(null);
  const recoverMissingItem = (key: string) => {
    const root = rootRef.current;
    if (!root || !canRecoverFocusWithin(root)) return false;
    // A lifecycle observation can move the same row to another tree.
    const target = [...root.querySelectorAll<HTMLElement>('[role="treeitem"]')].find(
      (row) => row.dataset.nodeId === key && isFocusAvailable(row),
    );
    target?.focus();
    return target !== undefined && target.ownerDocument.activeElement === target;
  };
  const { collapsed, toggle } = useTreeCollapse(viewerId);
  const actionLabels = sandboxTreeActionLabels(
    view === 'sandbox' ? groups : [],
    refreshError,
    currentTask,
  );

  return (
    <div className="resource-tree" ref={rootRef}>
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
        groups.map((group) => (
          <EnvironmentTree
            key={group.id}
            group={group}
            groupId={groupId}
            active={active}
            collapsed={collapsed}
            toggle={toggle}
            items={items}
            route={route}
            permissions={permissions}
            statusFilter={statusFilter}
            facts={facts}
            channelFacts={channelFacts}
            viewerId={viewerId}
            currentTask={currentTask}
            refreshError={refreshError}
            lifecycleBusy={lifecycleBusy}
            busySandboxIds={busySandboxIds}
            actionLabels={actionLabels}
            onNavigate={onNavigate}
            onAction={onAction}
            recoverMissingItem={recoverMissingItem}
          />
        ))
      )}
      {view === 'sandbox' && statusFilter === 'all' && visibleItems.length === 0 ? (
        <p className="resource-tree__empty">No Sandboxes</p>
      ) : null}
    </div>
  );
}
