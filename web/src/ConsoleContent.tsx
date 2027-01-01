import { AgentAccessPending, taskUnavailableTitle } from './agent/AgentAccessPending';
import { ComputerContext } from './agent/environment/context';
import { AgentSurface, Documents, SharedAgent } from './ConsolePages';
import { BotManagement } from './BotManagement';
import { useCallback, useContext, useMemo, useState } from 'react';
import { useCmaClient, useOperatorClient, usePublisherClient } from './api/context';
import { canOpenOperations } from './operator/capabilities';
import { AgentViewPositions } from './agent/viewPosition';
import { useAgentDraft } from './agent/draft';
import { AgentSidePanel } from './agent/AgentSidePanel';
import { desktopResumeRefresh } from './agent/DesktopWorkspace';
import { computerAvailability, prepareComputerReview, useConsoleComputer } from './ConsoleComputer';
import { affectsCurrentAgent, affectsCurrentDetail } from './agent/resourceChange';
import { useAgentController } from './agent/controller';
import type { ConsoleContentProps } from './ConsoleTypes';
import { LegacyProfileNotice } from './profile/LegacyProfileNotice';
import { RouteBoundary } from './routing/RouteBoundary';
import { lazyRoute } from './routing/lazyRoute';
import { RouteNavigationContext } from './routing/RouteNavigation';
import { isBotRoute, routePath } from './routing/routes';
import { useViewArrival } from './ui/arrivalMotion';
import { DeliverablePreviewFrame as AppFrame } from './agent/DeliverablePreviewFrame';
import { Sidebar } from './shell/Sidebar';
import { ManagerNavigation, useEnvironmentNavigation } from './shell/ManagerNavigation';
import { navigationAgent } from './shell/navigation';
import { useConsoleNavigation } from './data/navigation';
import { useResourceActions } from './ResourceActions';
import { consoleLinks, navigateFromSidebar } from './ConsoleLinks';
import { ShellCommandMenu } from './shell/ShellCommandMenu';
import {
  consoleAccount,
  consoleManagesTitle,
  ConsoleDownloadInterruption,
  ConsolePublisherView,
  NotFoundView,
  useConsoleDraftAccess,
  useConsoleFeedback,
  useConsoleTitle,
} from './ConsoleViews';
import { ConsoleLanding, useHomeAgentEntry } from './ConsoleLanding';
import { useTaskPreparationHandoff } from './preparation/TaskPreparationHandoff';
import { openingPreparationFallback } from './preparation/OpeningPreparation';
import { SandboxPage } from './sandbox/SandboxPage';
import './Console.css';
import * as agentRoutes from './resources/consoleAgentAccess';
import { useNavigationOpeningPreparation } from './agent/useOpeningPreparation';
import { AgentSharePage } from './resources/AgentSharePage';
import { ArtifactPublicationScope } from './resources/artifactRecovery';
import { SandboxAccessPage } from './resources/SandboxAccessPage';
import { WorkspaceAccessPage } from './resources/WorkspaceAccessPage';
import { useNavigationScope } from './resources/NavigationScope';
import { useConsoleScope } from './resources/useConsoleScope';
import { DocsPage } from './services/DocsPage';
import { useReportOwner } from './usage/metrics/reportOwner';
import { OperationsRoute } from './operator/OperationsRoute';
import { notificationCopy } from './vocabulary/notificationCopy';
import { useNotificationList, type NotificationsClient } from './data/notifications/queries';
import { EmptyState } from './ui/EmptyState';

const ConsoleInventory = lazyRoute(() =>
  import('./ConsoleInventory').then((module) => ({ default: module.ConsoleInventory })),
);

const NotificationsPage = lazyRoute(() =>
  import('./notifications/NotificationsPage').then((module) => ({
    default: module.NotificationsPage,
  })),
);

export function ConsoleContent(props: ConsoleContentProps) {
  const client = useCmaClient();
  const api = props.user.visitor ? undefined : client.notifications;
  return api ? <ConsoleWithNotifications {...props} api={api} /> : <ConsoleBody {...props} />;
}

function ConsoleWithNotifications({
  api,
  ...props
}: ConsoleContentProps & { readonly api: NotificationsClient }) {
  const inbox = useNotificationList(api, props.visible ?? true);
  return (
    <ConsoleBody
      {...props}
      notifications={api}
      unread={inbox.isError ? undefined : inbox.data?.unread_count}
    />
  );
}

function ConsoleBody({
  settlements,
  selectedRetired: observedRetired,
  retirementPending = false,
  user,
  authEpoch = 0,
  visible = true,
  route,
  onSignOut,
  onNavigate,
  onCreate,
  hierarchyRevision = 0,
  sidebarCollapsed: sharedCollapsed,
  onSidebarCollapsedChange,
  onServiceNavigate,
  notifications,
  unread,
}: ConsoleContentProps & {
  readonly notifications?: NotificationsClient;
  readonly unread?: number;
}) {
  const surfaceRef = useViewArrival(routePath(route), true, false);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const selectedAgent = route.kind === 'agent' ? route.agentId : undefined;
  const routeNavigation = useContext(RouteNavigationContext);
  const positions = useMemo(() => new AgentViewPositions(user.id), [user.id]);
  const viewPosition = useMemo(() => positions.forAgent(selectedAgent), [positions, selectedAgent]);
  const [artifactPublicationScope] = useState(() => new ArtifactPublicationScope());
  const client = useCmaClient();
  const scopeClient = user.visitor ? undefined : client.resourceViews;
  const scope = useConsoleScope(scopeClient, user.id, route, visible);
  const { value: navigationScope, select: setNavigationScope, scopeAccess } = scope;
  const scopeChoices = useNavigationScope(scopeClient, navigationScope);
  const draft = useAgentDraft(client, user.id, selectedAgent);
  const sandboxCommandScope = useMemo(() => ({ client, viewerId: user.id }), [client, user.id]);
  const access = agentRoutes.useConsoleAgentAccess(
    client,
    selectedAgent,
    user.id,
    authEpoch,
    onNavigate,
    visible,
    scope.agentAuthority,
    routeNavigation?.sequence === 0,
  );
  const { agentAccess, accessUncertain, shared, personalAgentId, fileDownload } = access;
  const selectedRetired = personalAgentId && !accessUncertain ? observedRetired : undefined;
  const prepareNavigationOpening = useNavigationOpeningPreparation(
    client,
    user.id,
    visible && navigationScope === '',
  );
  const onAgentIntent = useCallback(
    (agentId: string, active: boolean) => {
      if (active) AgentSurface.preload();
      prepareNavigationOpening(agentId, active);
    },
    [prepareNavigationOpening],
  );
  const operator = useOperatorClient();
  const publisher = usePublisherClient();
  const usagePrincipal = useReportOwner(user.id, user.capabilities, authEpoch);
  const { navigation, revision, refresh, revise } = useConsoleNavigation(
    client,
    hierarchyRevision,
    visible,
    settlements,
    route.kind === 'sandbox' ? route.sandboxId : agentAccess.personalLineage?.sandboxId,
  );
  const usageOverlay = routeNavigation?.path === '/usage' && access.canKeepPersonalView;
  const agent = useAgentController(client, personalAgentId, {
    viewerId: user.id,
    authEpoch,
    selectedRetired,
    // The Agent detail can classify retirement before the independently verified
    // parent witness arrives. Keep runtime reads closed during that interval.
    suspended: accessUncertain || retirementPending || (access.retired && !selectedRetired),
    authorizedLineage: agentAccess.personalLineage,
    summary: navigationAgent(navigation, selectedAgent)?.agent,
    onHierarchyChange: refresh,
    onDeleted: () => agentRoutes.leaveDeletedAgent(user.id, selectedAgent, onNavigate),
  });
  const ready = agent.state.status === 'ready' ? agent.state : undefined;
  const panelDetail =
    shared === undefined && personalAgentId === selectedAgent && ready?.detail.id === selectedAgent
      ? ready?.detail
      : undefined;
  const { panel, setPanel, computerObservation, ...panels } = useConsoleComputer(
    { client, subject: user.id, agentId: selectedAgent, authEpoch },
    surfaceRef,
    { desktop: panelDetail?.desktop === true, accessConfirmed: !accessUncertain },
  );
  const historyIncomplete = ready?.historyLoading || Boolean(ready?.historyUnavailable);
  useConsoleDraftAccess(user.id, access, agent.state, draft.recoveryBlocked);
  const isHome = route.kind === 'home' || route.kind === 'agent_manager';
  const { newAgent, permissions, ...landingCreation } = useHomeAgentEntry({
    client,
    user,
    authEpoch,
    navigationScope,
    scopeAccess,
    accessUncertain,
    taskUnavailable: access.taskUnavailable,
    isHome,
    onCreate: onCreate && (() => onCreate({ kind: 'new_agent' })),
  });
  const actions = useResourceActions(
    client,
    (target) => {
      if (affectsCurrentDetail(target, route)) refresh();
      else navigation.refreshFromEvent();
      if (affectsCurrentAgent(target, agent.state)) agent.refreshDetail();
    },
    onCreate,
    user.id,
    onNavigate,
    !accessUncertain,
    permissions,
    settlements,
    { view: routePath(route), environment: route.kind === 'sandbox', agentId: personalAgentId },
    authEpoch,
    navigation,
    (action, dismiss) =>
      agentRoutes.leaveAfterSidebarDelete(action, access, ready?.detail, onNavigate, dismiss)
        ? surfaceRef.current
        : null,
  );
  const feedback = visible && !accessUncertain ? actions.error : undefined;
  useConsoleFeedback({ viewerId: user.id, authEpoch, route }, feedback);
  const environments = useEnvironmentNavigation(
    navigation,
    actions.deletingSandboxIds,
    actions.unknownDeletingSandboxIds,
  );
  const canOpenTriggers = !user.visitor && user.capabilities.includes('publish_triggers');
  const [commandsOpen, setCommandsOpen] = useState(false);
  const hasAgentPanel = !agent.retained && Boolean(personalAgentId ?? access.sharedPanel);
  useConsoleTitle(route, (personalAgentId ?? shared) !== undefined);
  const taskPreparation = useTaskPreparationHandoff(
    { client, viewerId: user.id, authEpoch, agentId: selectedAgent },
    { accessUncertain, access: agentAccess.state, agent },
    surfaceRef,
  );
  const pendingAccess = client.resourceViews && !personalAgentId && !taskPreparation.operation;
  const content =
    route.kind === 'artifacts' || route.kind === 'document' ? (
      <Documents route={route} user={user} onNavigate={onNavigate} />
    ) : route.kind === 'notifications' ? (
      notifications ? (
        <NotificationsPage
          key={authEpoch}
          api={notifications}
          notificationId={route.notificationId}
          active={visible}
        />
      ) : (
        <EmptyState title={notificationCopy().inboxUnavailable} />
      )
    ) : route.kind === 'docs' ? (
      <DocsPage view={route.view} onNavigate={onNavigate} />
    ) : isBotRoute(route) ? (
      <BotManagement user={user} route={route} onNavigate={onNavigate} />
    ) : route.kind === 'agent_share' ? (
      <AgentSharePage
        key={route.shareId}
        shareId={route.shareId}
        owner={user.id}
        onScope={setNavigationScope}
        onRefresh={navigation.refreshFromEvent}
        onNavigate={onNavigate}
      />
    ) : route.kind === 'inventory' ? (
      <ConsoleInventory
        client={client.resourceViews}
        route={route}
        onScope={setNavigationScope}
        onNavigate={onNavigate}
      />
    ) : route.kind === 'agent' && shared !== undefined && client.resourceViews !== undefined ? (
      <SharedAgent
        key={shared.id}
        authEpoch={accessUncertain ? undefined : authEpoch}
        viewerId={user.id}
        client={client.resourceViews}
        web={client}
        computerObservation={computerObservation}
        detail={shared}
        onAccessChanged={agentAccess.reload}
        access={
          !accessUncertain && agentAccess.state.status === 'ready'
            ? agentAccess.state.value.access
            : undefined
        }
        publicationScope={artifactPublicationScope}
        onOpenFiles={client.files ? panels.openFiles : undefined}
      />
    ) : selectedAgent !== undefined && pendingAccess ? (
      <AgentAccessPending
        access={agentAccess}
        taskUnavailable={access.taskUnavailable}
        onNavigate={onNavigate}
      />
    ) : route.kind === 'agent' ? (
      <AgentSurface
        selectedRetired={selectedRetired}
        computerObservation={computerObservation}
        key={route.agentId}
        user={user}
        lifecycleClient={client}
        openingSetupOperation={taskPreparation.operation}
        openingComposerHeight={taskPreparation.composerHeight}
        setupDisclosure={taskPreparation.disclosure}
        draft={draft}
        agentId={route.agentId}
        viewerId={user.id}
        controller={agent}
        viewPosition={viewPosition}
        accessUncertain={accessUncertain || retirementPending}
        accessAuthorized={agentAccess.personalReady && !accessUncertain}
        recheckingDeliveries={access.recheckingPersonalView && !retirementPending}
        keepSettings={usageOverlay && !retirementPending}
        firstSendContext={{ authEpoch, visible: visible && !user.visitor }}
        filesOpen={panel === 'browser'}
        onFilesOpenChange={panels.setScreenOpen}
        onOpenFiles={client.files ? panels.openFiles : undefined}
        onNavigate={onNavigate}
        onPersonalHome={() => {
          setNavigationScope('');
          onNavigate({ kind: 'home' });
        }}
        permissions={permissions}
        actionsBusy={actions.pending}
        busySandboxIds={actions.busySandboxIds}
        onAgentAction={actions.select}
        onViewDeletionStatus={actions.viewDeletionStatus}
      />
    ) : route.kind === 'sandbox' ? (
      <SandboxAccessPage
        key={route.sandboxId}
        client={client.resourceViews}
        id={route.sandboxId}
        commandScope={sandboxCommandScope}
        onNavigate={onNavigate}
        personal={(accessUncertain, accessRetry) => (
          <SandboxPage
            client={client}
            sandboxId={route.sandboxId}
            viewerId={user.id}
            accessUncertain={accessUncertain}
            accessRetry={accessRetry}
            revision={revision}
            permissions={permissions}
            busy={actions.pending || actions.deletingSandboxIds.has(route.sandboxId)}
            lifecycleBusy={actions.busySandboxIds.has(route.sandboxId)}
            onAction={actions.select}
            onNavigate={onNavigate}
          />
        )}
      />
    ) : route.kind === 'workspace' ? (
      <WorkspaceAccessPage
        key={route.workspaceId}
        client={client}
        id={route.workspaceId}
        revision={revision}
        permissions={permissions}
        busy={actions.pending}
        onAction={actions.select}
        onNavigate={onNavigate}
      />
    ) : route.kind === 'event_worker_profiles' ||
      route.kind === 'event_worker_profile' ||
      ['profiles', 'profile', 'marketplace', 'marketplace_profile'].includes(route.kind) ? (
      <LegacyProfileNotice />
    ) : route.kind === 'operations' ? (
      <OperationsRoute
        operator={operator}
        notifications={notifications}
        capabilities={user.capabilities}
        principal={usagePrincipal}
        bindingDiagnostics={user.bindingDiagnostics === true}
      />
    ) : route.kind === 'triggers' || route.kind === 'trigger' || route.kind === 'trigger_embed' ? (
      <ConsolePublisherView
        publisher={publisher}
        user={user}
        route={route}
        onNavigate={onNavigate}
      />
    ) : route.kind === 'not_found' ? (
      <NotFoundView />
    ) : (
      <ConsoleLanding
        client={client}
        user={user}
        route={route}
        {...landingCreation}
        home={{
          ...environments.home,
          authEpoch,
          visible,
          navigation: scope.ready && navigationScope === '' ? navigation : undefined,
          scope: navigationScope,
          onRetry: navigation.refresh,
          onNavigate,
          onSetupHandoff: taskPreparation.retain,
        }}
        onCreated={(target) => {
          revise();
          onNavigate(target);
        }}
      />
    );
  return (
    <ComputerContext value={computerObservation}>
      <AppFrame
        previewScope={`${user.id}:${selectedAgent}:${accessUncertain}`}
        onPreviewOpen={() => setPanel(undefined)}
        phoneTitle={route.kind === 'inventory' ? null : 'Agent Manager'}
        homeMasthead={isHome}
        homeAction={newAgent}
        mainContent={{ id: 'agent-manager-main', path: selectedAgent && routePath(route) }}
        taskLayout
        workspaceDetails
        detailsOpen={hasAgentPanel && panel !== undefined}
        detailsExpanded={panels.computerExpanded}
        compactDetailsOverlay
        onDetailsClose={panels.dismissDetails}
        details={
          route.kind === 'agent' && hasAgentPanel ? (
            <AgentSidePanel
              key={`${route.agentId}:${authEpoch}:${access.sharedPanel}`}
              agentId={route.agentId}
              viewerId={user.id}
              shared={access.sharedPanel}
              sharedAccess={access.sharedPanel ? agentAccess : undefined}
              detail={panelDetail}
              onRefreshDesktopDetail={desktopResumeRefresh(
                agent,
                personalAgentId,
                user.id,
                panelDetail,
              )}
              onStopForControl={agent.interruptForControl}
              onPrepareComputerReview={prepareComputerReview(
                draft,
                user,
                personalAgentId,
                !accessUncertain,
              )}
              resourceAvailability={computerAvailability(access, agent.resourceAvailability)}
              canManageSandbox={permissions.pauseSandbox}
              panel={panel}
              onSelect={setPanel}
              fullscreenFallback={panels}
              conversation={ready?.conversation}
              observation={computerObservation}
              onClose={panels.closePanel}
              {...fileDownload.sidePanel}
              historyLoading={historyIncomplete}
              controlReady={agent.controlBaselineReady}
              onOpenSandbox={
                ready && (() => onNavigate({ kind: 'sandbox', sandboxId: ready.detail.sandbox.id }))
              }
            />
          ) : undefined
        }
        overlay={visible ? actions.overlay : undefined}
        sidebarCollapsed={sharedCollapsed ?? sidebarCollapsed}
        onSidebarCollapsedChange={onSidebarCollapsedChange ?? setSidebarCollapsed}
        sidebar={({ collapsed, onToggle, onNavigate: onSidebarNavigate }) => (
          <Sidebar
            collapsed={collapsed}
            onToggleCollapsed={onToggle}
            onNavigate={(next) => {
              onSidebarNavigate();
              (onServiceNavigate ?? onNavigate)(next);
            }}
            newAgent={newAgent && { ...newAgent, active: isHome && landingCreation.canCreate }}
            reserveTwoLineRefusal={!isHome}
            onNewAgentNavigate={onSidebarNavigate}
            onSearch={user.visitor ? undefined : () => setCommandsOpen(true)}
            links={consoleLinks(route, {
              triggers: canOpenTriggers,
              artifacts: client.documents !== undefined && !user.visitor,
              operations: canOpenOperations(user.capabilities),
              notifications: notifications !== undefined,
              unreadNotifications: unread,
            })}
            onHome={() => {
              setPanel(undefined);
              onSidebarNavigate();
              onNavigate({ kind: 'home' });
            }}
            navigation={
              <ManagerNavigation
                ref={environments.ref}
                authEpoch={authEpoch}
                selectedRetired={selectedRetired}
                attention={environments.attention}
                unknownDeletingSandboxIds={actions.unknownDeletingSandboxIds}
                client={scopeClient}
                scope={navigationScope}
                choices={scopeChoices}
                onScope={setNavigationScope}
                route={route}
                viewerId={user.id}
                navigation={navigation}
                settledDeletions={settlements?.requests}
                currentAgent={ready?.detail}
                currentActivity={ready?.activityStatus}
                currentTurnId={historyIncomplete ? undefined : ready?.conversation.latestTurnId}
                permissions={permissions}
                pending={actions.pending}
                busySandboxIds={actions.busySandboxIds}
                deletingSandboxIds={actions.deletingSandboxIds}
                onViewDeletion={actions.viewDeletion}
                onViewAllDeletions={actions.viewAllDeletionReceipts}
                onNavigate={navigateFromSidebar(onNavigate, onSidebarNavigate)}
                onRestoreTaskRoute={(target) => {
                  routeNavigation?.retainFocusOn(target);
                  onNavigate(target);
                }}
                onAgentIntent={navigationScope === '' ? onAgentIntent : undefined}
                onAction={(action) => actions.selectFromSidebar(action, onSidebarNavigate)}
              />
            }
            account={consoleAccount(user, collapsed, onSignOut, onNavigate, onSidebarNavigate)}
          />
        )}
        center={
          <main
            id="agent-manager-main"
            className="console__surface"
            data-agent-route={route.kind === 'agent' || undefined}
            ref={surfaceRef}
            tabIndex={-1}
          >
            <ShellCommandMenu
              open={commandsOpen}
              onOpenChange={setCommandsOpen}
              enabled={!user.visitor}
              navigation={navigation}
              onNavigate={onNavigate}
              onOpenEnvironments={() => environments.ref.current?.openEnvironments()}
              onNewAgent={
                newAgent?.unavailableReason || newAgent?.checking ? undefined : newAgent?.onCreate
              }
              canOpenTriggers={canOpenTriggers}
              canOpenOperations={canOpenOperations(user.capabilities)}
            />
            {actions.notice}
            <ConsoleDownloadInterruption notice={fileDownload.notice} />
            <RouteBoundary
              route={route}
              managesTitle={consoleManagesTitle(route)}
              withdrawnTitle={access.taskUnavailable ? taskUnavailableTitle : undefined}
              fallback={openingPreparationFallback(
                taskPreparation.fallback,
                { client, viewerId: user.id, authEpoch, visible },
                taskPreparation.disclosure,
                taskPreparation.composerHeight,
              )}
            >
              {content}
            </RouteBoundary>
          </main>
        }
      />
    </ComputerContext>
  );
}
