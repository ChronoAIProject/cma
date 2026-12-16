import { PersonalSandboxHandoff } from './personalSandboxHandoff';
import { focusTarget } from '../ui/focus';
import { AsyncStatus } from '../ui/AsyncStatus';
import { SidebarContext } from './sidebarContext';
import {
  useContext,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type Ref,
} from 'react';
import { RetiredAgentRow } from './PersonalAgentTree';
import { Tree as NavigationTree } from '../ui/Tree';
import { DeletionProgressList } from './DeletionProgressList';
import { isSandboxDeletionDismissed } from '../deletionRecovery';
import { runtimeAttention, type RuntimeAttention } from './runtimeAttention';
import { SkeletonRows } from '../ui/Skeleton';
import type { AgentDetail, SandboxSummary } from '../api/types';
import type { DeletionRequest } from '../deletion';
import type { AppRoute } from '../routing/routes';
import type { ResourceViewsClient } from '../resources/client';
import {
  NavigationScopePicker,
  useNavigationScope,
  type NavigationScopeChoices,
} from '../resources/NavigationScope';
import { ScopedNavigation } from '../resources/ScopedNavigation';
import { Button } from '../ui/Button';
import { sameAgent } from '../agent/status';
import type { ActivityStatus } from '../agent/activityStatus';
import { Tree, type TreeAction, type TreePermissions } from './Tree';
import type { useNavigation } from './navigation';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { NavigationFilters, type NavigationView } from './NavigationFilters';
import { TreeCreationScope } from './treeCreationScope';
import { useNavigationFilterState } from './navigationFilterState';
import { useTreeFocus } from './useTreeFocus';
import type { EnvironmentNavigationHandle } from './useEnvironmentNavigation';

export { useEnvironmentNavigation } from './useEnvironmentNavigation';
export type { EnvironmentNavigationHandle } from './useEnvironmentNavigation';

export function ManagerNavigation(props: Parameters<typeof ViewerNavigation>[0]) {
  return <ViewerNavigation key={`${props.viewerId}:${props.authEpoch ?? 0}`} {...props} />;
}

function isNavigationViewRoute(route: AppRoute): boolean {
  return (
    route.kind === 'home' ||
    route.kind === 'agent_manager' ||
    route.kind === 'agent' ||
    route.kind === 'agent_share' ||
    route.kind === 'inventory' ||
    route.kind === 'sandbox' ||
    route.kind === 'workspace'
  );
}

function ViewerNavigation({
  ref,
  authEpoch = 0,
  selectedRetired,
  attention,
  unknownDeletingSandboxIds,
  client,
  scope,
  choices,
  route,
  viewerId,
  navigation,
  currentAgent,
  currentActivity,
  currentTurnId,
  permissions,
  pending,
  busySandboxIds,
  deletingSandboxIds,
  settledDeletions,
  onScope,
  onViewDeletion,
  deletionReceipts,
  isDeletionStopped,
  onViewDeletionReceipt,
  onNavigate,
  onRestoreTaskRoute = onNavigate,
  onAgentIntent,
  onAction,
}: {
  readonly ref?: Ref<EnvironmentNavigationHandle>;
  readonly authEpoch?: number;
  readonly selectedRetired?: {
    readonly detail: AgentDetail;
    readonly viewerId: string;
    readonly authEpoch: number;
  };
  readonly attention?: RuntimeAttention;
  readonly unknownDeletingSandboxIds?: ReadonlySet<string>;
  readonly client?: ResourceViewsClient;
  readonly scope: string;
  readonly choices?: NavigationScopeChoices;
  readonly route: AppRoute;
  readonly viewerId: string;
  readonly navigation: ReturnType<typeof useNavigation>;
  readonly currentAgent?: AgentDetail;
  readonly currentActivity?: ActivityStatus;
  readonly currentTurnId?: string;
  readonly permissions: TreePermissions;
  readonly pending: boolean;
  readonly busySandboxIds: ReadonlySet<string>;
  readonly deletingSandboxIds: ReadonlySet<string>;
  readonly settledDeletions?: readonly DeletionRequest[];
  readonly onScope: (scope: string) => void;
  readonly onViewDeletion: (id: string) => void;
  readonly deletionReceipts?: readonly DeletionRequest[];
  readonly isDeletionStopped?: (request: DeletionRequest) => boolean;
  readonly onViewDeletionReceipt?: (request: DeletionRequest) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onRestoreTaskRoute?: (route: AppRoute) => void;
  readonly onAgentIntent?: (agentId: string, active: boolean) => void;
  readonly onAction: (action: TreeAction) => void;
}) {
  const takePersonalSandboxHandoff = useContext(PersonalSandboxHandoff);
  const [view, setView] = useState<NavigationView>('agent');
  const [environmentScope, setEnvironmentScope] = useState('');
  const sidebar = useContext(SidebarContext);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [environmentsOpened, setEnvironmentsOpened] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const statusButtonRef = useRef<HTMLButtonElement>(null);
  const filterButtonRef = useRef<HTMLButtonElement>(null);
  const tasksButtonRef = useRef<HTMLButtonElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef: root,
    keys: ['show-all'],
    fallbackRef: filtersOpen ? statusButtonRef : filterButtonRef,
    active: view === 'agent' && !sidebar?.collapsed,
  });
  const scrollport = useRef<HTMLDivElement>(null);
  const taskScrollTop = useRef(0);
  const taskPanel = useRef<HTMLDivElement>(null);
  const taskFocus = useRef<HTMLElement | null>(null);
  const activeScope = view === 'sandbox' ? environmentScope : scope;
  const personalFocus = useFocusRecovery({
    rootRef: root,
    keys: scope ? ['personal'] : [],
    fallbackRef: tasksButtonRef,
    active: view === 'agent' && !sidebar?.collapsed,
  });
  const localChoices = useNavigationScope(choices === undefined ? client : undefined, activeScope);
  const scopeChoices = choices ?? localChoices;
  const filters = useNavigationFilterState(viewerId, activeScope);
  const { statuses } = filters;
  const [taskReturn, setTaskReturn] = useState({
    route,
    scope,
    scrollTop: 0,
    status: statuses.agent,
  });
  const modeChanged = useRef(false);
  const refreshRequestedFor = useRef<string | undefined>(undefined);
  const status = statuses[view];
  const routeInNavigationView = isNavigationViewRoute(route);
  function selectScope(next: string) {
    if (view === 'sandbox') setEnvironmentScope(next);
    onScope(next);
  }
  function selectView(next: NavigationView, nextEnvironmentScope = environmentScope) {
    if (sidebar?.collapsed) {
      modeChanged.current = true;
      sidebar.toggle();
    }
    if (view === next) {
      if (next === 'agent' && !routeInNavigationView) onNavigate({ kind: 'agent_manager' });
      return;
    }
    modeChanged.current = true;
    if (next === 'sandbox') {
      setTaskReturn({
        route,
        scope,
        status: statuses.agent,
        scrollTop: sidebar?.collapsed
          ? taskScrollTop.current
          : (scrollport.current?.scrollTop ?? 0),
      });
      setFiltersOpen(false);
      setEnvironmentsOpened(true);
      if (scope !== nextEnvironmentScope) onScope(nextEnvironmentScope);
    } else {
      if (scope !== taskReturn.scope) onScope(taskReturn.scope);
      const returnRoute: AppRoute = isNavigationViewRoute(taskReturn.route)
        ? taskReturn.route
        : { kind: 'agent_manager' };
      if (route !== returnRoute) onRestoreTaskRoute(returnRoute);
    }
    setView(next);
  }
  function openEnvironments(
    options?: Parameters<EnvironmentNavigationHandle['openEnvironments']>[0],
  ) {
    const targetScope = options?.scope === 'personal' ? '' : environmentScope;
    if (targetScope !== environmentScope) setEnvironmentScope(targetScope);
    selectView('sandbox', targetScope);
    if (view === 'sandbox' && scope !== targetScope) onScope(targetScope);
    if (options?.status) filters.select('sandbox', options.status, targetScope);
    if (options?.sandboxId) onNavigate({ kind: 'sandbox', sandboxId: options.sandboxId });
  }
  useImperativeHandle(ref, () => ({ openEnvironments }));
  useLayoutEffect(() => {
    if (route.kind !== 'agent_manager' || !takePersonalSandboxHandoff) return;
    let mounted = true;
    queueMicrotask(() => {
      if (mounted && takePersonalSandboxHandoff(viewerId, authEpoch))
        openEnvironments({ scope: 'personal' });
    });
    return () => {
      mounted = false;
    };
  });
  useLayoutEffect(() => {
    if (currentAgent === undefined || navigation.status !== 'ready') return;
    const summary = navigation.items
      .flatMap((item) => item.workspaces)
      .flatMap((workspace) => workspace.agents)
      .find((agent) => agent.id === currentAgent.id);
    if (summary === undefined || summary.updatedAt === currentAgent.updatedAt) {
      refreshRequestedFor.current = undefined;
      return;
    }
    const request = `${currentAgent.id}:${currentAgent.updatedAt}`;
    if (refreshRequestedFor.current === request) return;
    refreshRequestedFor.current = request;
    navigation.refreshFromEvent();
  }, [currentAgent, navigation]);
  useLayoutEffect(() => {
    if (!modeChanged.current || sidebar?.collapsed) return;
    modeChanged.current = false;
    const mode = root.current?.querySelector<HTMLButtonElement>(`[data-navigation-mode="${view}"]`);
    const task = taskPanel.current?.contains(taskFocus.current)
      ? taskFocus.current
      : taskPanel.current?.querySelector<HTMLElement>('[data-node-id][aria-selected="true"]');
    focusTarget(view === 'agent' ? (task ?? mode) : mode, { preventScroll: true });
    if (scrollport.current)
      scrollport.current.scrollTop = view === 'agent' ? taskReturn.scrollTop : 0;
  }, [view, sidebar?.collapsed, taskReturn.scrollTop]);
  const retired =
    scope === '' &&
    selectedRetired?.viewerId === viewerId &&
    selectedRetired.authEpoch === authEpoch &&
    route.kind === 'agent' &&
    route.agentId === selectedRetired.detail.id &&
    selectedRetired.detail.sandbox.status === 'retired' &&
    selectedRetired.detail.worktree.agentId === selectedRetired.detail.id &&
    selectedRetired.detail.worktree.workspaceId === selectedRetired.detail.workspace.id &&
    selectedRetired.detail.worktree.sandboxId === selectedRetired.detail.sandbox.id
      ? selectedRetired.detail
      : undefined;
  const observedAttention =
    attention ??
    runtimeAttention(navigation, {
      accepted: deletingSandboxIds,
      unknown: unknownDeletingSandboxIds ?? new Set(),
    });
  const deletions = new Map<
    string,
    Pick<SandboxSummary, 'id' | 'name'> &
      Partial<Pick<SandboxSummary, 'status' | 'lifecycle'>> & { unknown?: boolean }
  >();
  if (scope === '') {
    for (const id of deletingSandboxIds) deletions.set(id, { id, name: 'Environment' });
    for (const id of unknownDeletingSandboxIds ?? [])
      if (!deletions.has(id)) deletions.set(id, { id, name: 'Environment', unknown: true });
    if (navigation.status === 'ready')
      for (const { sandbox } of navigation.items) {
        if (
          settledDeletions?.some(
            ({ action }) => action.kind === 'delete_sandbox' && action.sandboxId === sandbox.id,
          )
        )
          continue;
        if (
          sandbox.status === 'retiring' &&
          !deletions.has(sandbox.id) &&
          isSandboxDeletionDismissed(viewerId, sandbox.id)
        )
          continue;
        if (sandbox.status === 'retiring' || deletions.has(sandbox.id))
          deletions.set(sandbox.id, {
            ...deletions.get(sandbox.id),
            id: sandbox.id,
            name: sandbox.name,
            status: sandbox.status,
            lifecycle: navigation.refreshError ? undefined : sandbox.lifecycle,
            unknown: sandbox.status === 'retiring' ? false : deletions.get(sandbox.id)?.unknown,
          });
        if (
          !navigation.refreshError &&
          sandbox.status === 'retired' &&
          !deletions.get(sandbox.id)?.unknown
        )
          deletions.delete(sandbox.id);
      }
  }
  // The tree can unmount during account renewal while its focused row still has a parent.
  const environmentFocus = useTreeFocus(
    view === 'sandbox' && environmentScope === '',
    filtersOpen ? statusButtonRef : filterButtonRef,
    navigation.status === 'loading',
  );
  const navigationPanel = (panelView: NavigationView) => (
    <ScopedNavigation
      route={panelView === 'agent' && view === 'sandbox' ? taskReturn.route : route}
      client={client}
      scope={
        panelView === 'sandbox' ? environmentScope : view === 'sandbox' ? taskReturn.scope : scope
      }
      choices={scopeChoices}
      view={panelView}
      onReturnToPersonal={() => {
        filters.select('agent', statuses.agent, '');
        setFiltersOpen(false);
        selectScope('');
        personalFocus.focusFallback();
      }}
      returnToPersonalRef={panelView === 'agent' ? personalFocus.itemRef('personal') : undefined}
      statusFilter={
        panelView === 'agent' && view === 'sandbox' ? taskReturn.status : statuses[panelView]
      }
      onNavigate={onNavigate}
      personal={
        <>
          {navigation.status === 'ready' ? (
            <>
              {navigation.refreshError ? (
                <Button size="sm" onClick={navigation.refresh}>
                  Try again
                </Button>
              ) : null}
              <Tree
                selectedRetired={retired}
                onShowAll={() => filters.select('agent', 'all')}
                showAllRef={panelView === 'agent' ? itemRef('show-all') : undefined}
                focusFallbackRef={filtersOpen ? statusButtonRef : filterButtonRef}
                restoreRowFocus={panelView !== 'sandbox'}
                attention={observedAttention}
                showDeletionProgress={false}
                currentTask={
                  currentAgent && (currentActivity !== undefined || currentTurnId !== undefined)
                    ? { agent: currentAgent, status: currentActivity, turnId: currentTurnId }
                    : undefined
                }
                active={panelView === view}
                resourceClient={client}
                viewerId={viewerId}
                view={panelView}
                statusFilter={
                  panelView === 'agent' && view === 'sandbox'
                    ? taskReturn.status
                    : statuses[panelView]
                }
                items={navigation.items.map((item) => ({
                  ...item,
                  workspaces: item.workspaces.map((workspace) => ({
                    ...workspace,
                    agents: workspace.agents.map((summary) =>
                      (() => {
                        const current =
                          currentAgent !== undefined && sameAgent(currentAgent, summary)
                            ? currentAgent
                            : undefined;
                        return current
                          ? {
                              ...summary,
                              status: current.status,
                              title: current.title,
                              ownerTitle: current.ownerTitle,
                              runtimeMetadata: current.runtimeMetadata,
                              taskStatus: summary.taskStatus,
                            }
                          : summary;
                      })(),
                    ),
                  })),
                }))}
                refreshError={navigation.refreshError}
                lifecycleBusy={pending}
                busySandboxIds={busySandboxIds}
                deletingSandboxIds={deletingSandboxIds}
                onViewDeletion={onViewDeletion}
                route={route}
                permissions={permissions}
                onNavigate={onNavigate}
                onAgentIntent={onAgentIntent}
                onAction={onAction}
              />
            </>
          ) : navigation.status === 'loading' ? (
            <SkeletonRows rows={4} label="Loading tasks" />
          ) : (
            <div className="console__navigation-status" role="alert">
              <p>{navigation.message}</p>
              <Button onClick={navigation.refresh}>Try again</Button>
            </div>
          )}
          {panelView === 'agent' && navigation.status !== 'ready' && retired ? (
            <NavigationTree
              aria-label="Personal Agents"
              className="agent-navigation"
              selectedKey={`agent:${retired.id}`}
            >
              <RetiredAgentRow detail={retired} onNavigate={onNavigate} />
            </NavigationTree>
          ) : null}
        </>
      }
    />
  );
  return (
    <div ref={root} tabIndex={-1} className="manager-navigation" data-navigation-view={view}>
      <NavigationFilters
        tasksButtonRef={tasksButtonRef}
        statusButtonRef={statusButtonRef}
        filterButtonRef={filterButtonRef}
        scope={
          client === undefined ? undefined : (
            <NavigationScopePicker
              choices={scopeChoices}
              value={activeScope}
              onChange={selectScope}
            />
          )
        }
        scopeSummary={
          client === undefined
            ? undefined
            : (scopeChoices.options.find((option) => option.value === activeScope)?.label ??
              'Personal')
        }
        scopeActive={client !== undefined && activeScope !== ''}
        view={view}
        selectedView={routeInNavigationView ? view : null}
        onView={selectView}
        open={filtersOpen}
        onOpenChange={setFiltersOpen}
        status={status}
        onStatus={(next) => filters.select(view, next)}
        onClear={() => {
          filters.clear();
          if (activeScope !== '') selectScope('');
        }}
      />
      {filters.unavailable ? (
        <AsyncStatus as="p" live="polite" className="resource-tree__notice">
          Filters apply now but cannot be remembered after refresh.
        </AsyncStatus>
      ) : null}
      <div
        ref={scrollport}
        className="manager-navigation__list"
        onScroll={(event) => {
          if (view === 'agent' && !sidebar?.collapsed)
            taskScrollTop.current = event.currentTarget.scrollTop;
        }}
      >
        <TreeCreationScope viewerId={viewerId}>
          <div
            ref={taskPanel}
            hidden={view !== 'agent'}
            onFocusCapture={(event) => {
              const row = (event.target as HTMLElement).closest<HTMLElement>('[data-node-id]');
              if (row) taskFocus.current = row;
            }}
          >
            {navigationPanel('agent')}
          </div>
          {environmentsOpened ? (
            <div hidden={view !== 'sandbox'} {...environmentFocus}>
              {navigationPanel('sandbox')}
            </div>
          ) : null}
        </TreeCreationScope>
      </div>
      {!sidebar?.collapsed ? (
        <DeletionProgressList
          footer
          sandboxes={[...deletions.values()]}
          receipts={deletionReceipts}
          isStopped={isDeletionStopped}
          onViewStatus={onViewDeletion}
          onViewReceipt={onViewDeletionReceipt}
        />
      ) : null}
    </div>
  );
}
