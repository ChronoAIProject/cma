import type { SandboxStanding } from '@cma/client';
import { PersonalSandboxHandoff } from './shell/personalSandboxHandoff';
import { focusTarget } from './ui/focus';
import { Console } from './Console';
import { Operations } from './ConsolePages';
import { ConnectionReturnPage } from './connections/ConnectionReturnPage';
import { useAuth } from './auth/context';
import { useAccessGate } from './auth/useAccessGate';
import { ShellLoading } from './ui/Skeleton';
import { SignInLanding } from './landing/SignInLanding';
import { HomeLanding } from './landing/HomeLanding';
import type { LegalTerms } from './auth/types';
import { LegalConsentDialog } from './auth/LegalConsentDialog';
import { ConsentDocuments } from './auth/ConsentDocuments';
import { lazyRoute } from './routing/lazyRoute';
import { RouteBoundary, RouteLoading } from './routing/RouteBoundary';
import { RouteNavigation } from './routing/RouteNavigation';
import { routeLoadingLabel } from './routing/routePresentation';
import { AsyncStatus } from './ui/AsyncStatus';
import usageLoading from './usage/UsageLoading.module.css';
import { isBotRoute, routePath } from './routing/routes';
import { RouterRoot } from './routing/RouterRoot';
import { useAppRouter } from './routing/useRouter';
import type { AppRouter, AppRoute } from './routing/routes';
import {
  observeTaskPrefillIdentity,
  taskPrefillPending,
  taskPrefillSignInTarget,
  TaskPrefillReady,
  PrefillConsentReceipt,
} from './routing/taskPrefill';
import './styles/tokens.css';
import './styles/design-platform.css';
import './styles/effects-typography.css';
import './styles/scrollbar.css';
import './styles/shiki.css';
import './styles/base.css';
import './styles/components.css';
import './AppError.css';
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Presence } from './ui/Presence';
import { IdentityNotice, IdentityError } from './auth/IdentityNotice';
import { useCmaClient, useCreationClient, usePublicClient } from './api/context';
import type { CreationRequest } from './create/CreationFlow';
import { ReferenceProvider } from './profiles/ReferenceLink';
import { forgetIntent, readIntent } from './public/intent';
const UsageDialog = lazyRoute(() =>
  import('./usage/UsageDialog').then((module) => ({ default: module.UsageDialog })),
);
const CreationFlow = lazyRoute(() =>
  import('./create/CreationFlow').then((module) => ({ default: module.CreationFlow })),
);
const PublicJourney = lazyRoute(() =>
  import('./public/PublicJourney').then((module) => ({ default: module.PublicJourney })),
);
import { ServiceBody } from './services/ServiceBody';
import { GatewayPortalRoute } from './services/GatewayPortalRoute';
import { SandboxFundingContext, useSandboxStanding } from './data/sandboxStanding';
import { useReportOwner } from './usage/metrics/reportOwner';
import { AccountDeletionPage } from './profile/AccountDeletionPage';
import { QueryIdentityProvider } from './data/QueryIdentityProvider';
import { FileSaveProvider } from './data/agentFiles/save';

const AUTHENTICATED_HOME_ROUTE: AppRoute = { kind: 'agent_manager' };
const USAGE_ROUTE: AppRoute = { kind: 'usage' };
const QueryDevtools =
  import.meta.env.DEV && import.meta.env.MODE !== 'fixtures'
    ? lazy(() => import('./data/QueryDevtools'))
    : null;

export function App() {
  const browserRouter = useAppRouter();
  const client = useCmaClient();
  const { state: identity, explicitlySignedOut } = useAuth();
  useLayoutEffect(() => {
    observeTaskPrefillIdentity(identity, explicitlySignedOut);
  }, [identity, explicitlySignedOut]);
  const identityScope =
    identity.status === 'authenticated'
      ? JSON.stringify([
          identity.user.id,
          identity.user.visitor,
          [...identity.user.capabilities].sort(),
        ])
      : identity.status === 'anonymous' || explicitlySignedOut
        ? 'anonymous'
        : undefined;
  const [scope, setScope] = useState({ identity: identityScope, epoch: 0 });
  if (identityScope !== undefined && scope.identity !== identityScope)
    setScope({ identity: identityScope, epoch: scope.epoch + 1 });
  return (
    <RouterRoot>
      <QueryIdentityProvider epoch={scope.epoch}>
        <FileSaveProvider client={client.files}>
          <RouteNavigation
            route={browserRouter.route}
            backgroundRoute={browserRouter.backgroundRoute}
          >
            <AppContent browserRouter={browserRouter} authEpoch={scope.epoch} />
          </RouteNavigation>
        </FileSaveProvider>
        {QueryDevtools && (
          <Suspense fallback={null}>
            <QueryDevtools />
          </Suspense>
        )}
      </QueryIdentityProvider>
    </RouterRoot>
  );
}

function AppContent({
  browserRouter,
  authEpoch,
}: {
  readonly browserRouter: AppRouter;
  readonly authEpoch: number;
}) {
  const { state: identity, signOut } = useAuth();
  const usageOwner = useReportOwner(
    identity.status === 'authenticated' ? identity.user.id : undefined,
    identity.status === 'authenticated' ? identity.user.capabilities : [],
    authEpoch,
  );
  const { navigate } = browserRouter;
  const client = useCmaClient();
  const route = browserRouter.route.kind;
  const usageOpen = route === 'usage';
  const funding = useSandboxStanding(
    client.usageViews?.sandboxStanding,
    identity.status === 'authenticated' &&
      (usageOpen ||
        route === 'agent' ||
        route === 'sandbox' ||
        route === 'workspace' ||
        route === 'agent_manager' ||
        (browserRouter.route.kind === 'inventory' &&
          !browserRouter.route.shared &&
          !browserRouter.route.organization)),
  );
  const pendingSandboxList = useRef<{
    readonly owner: string;
    readonly epoch: number;
    readonly standing: SandboxStanding;
  }>(undefined);
  const openPersonalSandboxes = (standing: SandboxStanding) => {
    if (
      identity.status !== 'authenticated' ||
      identity.user.visitor ||
      !funding.canFollowReturn(standing)
    )
      return;
    const request = { owner: identity.user.id, epoch: authEpoch, standing };
    navigate(AUTHENTICATED_HOME_ROUTE, {
      onCommit: () => {
        pendingSandboxList.current = request;
      },
    });
  };
  const takePersonalSandboxHandoff = (viewerId: string, epoch: number) => {
    if (route !== 'agent_manager') return false;
    const pending = pendingSandboxList.current;
    pendingSandboxList.current = undefined;
    return (
      pending?.owner === viewerId &&
      pending.epoch === epoch &&
      funding.canFollowReturn(pending.standing)
    );
  };
  const consumeBillingReturn = useCallback(() => {
    navigate(USAGE_ROUTE, { replace: true });
  }, [navigate]);
  const [visitedUsage, setVisitedUsage] = useState(usageOpen);
  if (usageOpen && !visitedUsage) setVisitedUsage(true);
  const usageDialog =
    identity.status === 'authenticated' && (usageOpen || visitedUsage) ? (
      <RouteBoundary
        route={USAGE_ROUTE}
        focus={false}
        fallback={
          usageOpen && (
            <AsyncStatus as="section" live="polite" className={usageLoading.status}>
              {routeLoadingLabel(USAGE_ROUTE)}
            </AsyncStatus>
          )
        }
      >
        <UsageDialog
          key={identity.user.id}
          client={client.usageViews}
          principal={usageOwner}
          open={usageOpen}
          appearanceNotice={browserRouter.usageAppearanceNotice}
          billingReturn={browserRouter.billingReturn}
          consumeBillingReturn={consumeBillingReturn}
          openPersonalSandboxes={openPersonalSandboxes}
          onClose={() => browserRouter.closeUsage?.()}
        />
      </RouteBoundary>
    ) : null;
  const publicJourney =
    browserRouter.route.kind === 'public_trigger' || browserRouter.route.kind === 'launch';
  const consentContent = publicJourney ? (
    <AgentApp router={browserRouter} authEpoch={authEpoch} />
  ) : (
    usageDialog
  );
  const legalTerms = identity.status === 'authenticated' ? identity.user.legalTerms : undefined;
  const consentScope =
    identity.status === 'authenticated' && legalTerms && client.legalConsent
      ? JSON.stringify([identity.user.id, legalTerms.version])
      : undefined;
  const [prefillConsent, setPrefillConsent] = useState<string>();
  const prefillWaitingForConsent =
    taskPrefillPending() && consentScope !== undefined && prefillConsent !== consentScope;
  const [resolvedDocuments, setResolvedDocuments] = useState<{
    scope: string | undefined;
    terms: LegalTerms | undefined;
  }>();
  if (resolvedDocuments && resolvedDocuments.scope !== consentScope)
    setResolvedDocuments(undefined);
  const resolveDocuments = useCallback(
    (terms: LegalTerms | undefined) => setResolvedDocuments({ scope: consentScope, terms }),
    [consentScope],
  );
  const consentDocuments =
    consentScope === undefined
      ? undefined
      : resolvedDocuments?.scope === consentScope
        ? resolvedDocuments.terms
        : null;
  const accountContent =
    identity.status === 'authenticated' &&
    legalTerms !== undefined &&
    client.legalConsent !== undefined ? (
      <LegalConsentDialog
        key={`${identity.user.id}:${legalTerms.version}`}
        terms={legalTerms}
        owner={identity.user.id}
        client={client.legalConsent}
        onTermsResolved={resolveDocuments}
        checkingFallback={publicJourney ? <RouteLoading label="Checking the terms" /> : undefined}
        onSignOut={() => {
          if (browserRouter.route.kind === 'public_trigger') {
            const intent = readIntent(routePath(browserRouter.route));
            if (intent && !intent.submitted) forgetIntent(intent.id);
          }
          void signOut();
        }}
      >
        {consentContent}
        {prefillWaitingForConsent && (
          <PrefillConsentReceipt scope={consentScope} onReady={setPrefillConsent} />
        )}
      </LegalConsentDialog>
    ) : (
      consentContent
    );
  const redirectHome = identity.status === 'authenticated' && browserRouter.route.kind === 'home';
  useLayoutEffect(() => {
    if (redirectHome) navigate(AUTHENTICATED_HOME_ROUTE, { replace: true });
  }, [redirectHome, navigate]);
  // Render the destination immediately, before the home URL is replaced, so
  // resolving identity never paints the anonymous landing for a signed-in owner.
  const router: AppRouter = redirectHome
    ? { ...browserRouter, route: AUTHENTICATED_HOME_ROUTE }
    : usageOpen
      ? { ...browserRouter, route: browserRouter.backgroundRoute ?? AUTHENTICATED_HOME_ROUTE }
      : browserRouter;
  /*
   * Retained portal work belongs to one known identity: a signed-in owner or a
   * signed-out visitor. The portal is not mounted while that identity is being
   * established, and an outage that hides it does not replace the instance: the
   * first known identity adopts what was mounted. Only a change from one known
   * identity to another discards what the portal retained. Keying on the
   * unresolved state remounted the portal when sign-in resolved, discarding a
   * channel editor the owner had already opened.
   */
  const knownIdentity =
    identity.status === 'authenticated'
      ? `user:${identity.user.id}`
      : identity.status === 'anonymous'
        ? 'anonymous'
        : undefined;
  const [portalOwner, setPortalOwner] = useState({ identity: knownIdentity, generation: 0 });
  if (knownIdentity !== undefined && knownIdentity !== portalOwner.identity)
    setPortalOwner({
      identity: knownIdentity,
      generation:
        portalOwner.identity === undefined ? portalOwner.generation : portalOwner.generation + 1,
    });
  const service =
    router.route.kind === 'event_gateway' || isBotRoute(router.route) ? 'event-gateway' : undefined;
  const [lastGatewayRoute, setLastGatewayRoute] = useState<AppRoute>(
    service ? router.route : { kind: 'event_gateway' },
  );
  if (service && lastGatewayRoute !== router.route) setLastGatewayRoute(router.route);
  const gatewayRoute = service ? router.route : lastGatewayRoute;
  const [visitedGateway, setVisitedGateway] = useState(service !== undefined);
  if (service && !visitedGateway) setVisitedGateway(true);
  const home = router.route.kind === 'home';
  const [sidebarState, setSidebarState] = useState({ home, collapsed: home });
  // Reset only when crossing the home boundary, including browser history.
  // Navigation within a service or between services retains the manual choice.
  if (sidebarState.home !== home) setSidebarState({ home, collapsed: home });
  const sidebar = {
    sidebarCollapsed: sidebarState.collapsed,
    onSidebarCollapsedChange: (collapsed: boolean) => setSidebarState({ home, collapsed }),
  };
  const deletionVisible = router.route.kind === 'account_deletion';
  const agentVisible = service === undefined && !home && !deletionVisible;
  const agentBody = useRef<HTMLDivElement>(null);
  const returnFocusToAgent = useRef(false);
  useLayoutEffect(() => {
    if (!agentVisible || !returnFocusToAgent.current) return;
    returnFocusToAgent.current = false;
    const body = agentBody.current;
    // The signed-out and loading views do not have the Agent Manager landmark.
    focusTarget(body?.querySelector<HTMLElement>('#agent-manager-main') ?? body);
  }, [agentVisible]);
  const [lastAgentRoute, setLastAgentRoute] = useState<AppRoute>(
    agentVisible ? router.route : { kind: 'agent_manager' },
  );
  const [visitedAgent, setVisitedAgent] = useState(agentVisible);
  if (agentVisible && lastAgentRoute !== router.route) {
    setLastAgentRoute(router.route);
    setVisitedAgent(true);
  }
  if (publicJourney)
    return (
      <div className="service-shell">
        <IdentityNotice />
        {accountContent}
      </div>
    );
  const navigateService = (next: AppRoute) =>
    next.kind === 'agent_manager'
      ? router.navigate(lastAgentRoute, { restore: true })
      : router.navigate(next);
  const shell = (
    <div className="service-shell">
      <IdentityNotice />
      {accountContent}
      {home ? (
        <ServiceBody>
          <RouteBoundary route={router.route}>
            <HomeLanding />
          </RouteBoundary>
        </ServiceBody>
      ) : null}
      {deletionVisible ? (
        <ServiceBody>
          <RouteBoundary route={router.route}>
            <AccountDeletionPage
              onBack={() => {
                returnFocusToAgent.current = true;
                navigateService(AUTHENTICATED_HOME_ROUTE);
              }}
            />
          </RouteBoundary>
        </ServiceBody>
      ) : null}
      {agentVisible || visitedAgent ? (
        <ServiceBody visible={agentVisible} focusRef={agentBody}>
          <AgentApp
            router={{ ...router, route: agentVisible ? router.route : lastAgentRoute }}
            authEpoch={authEpoch}
            visible={agentVisible && !usageOpen}
            onServiceNavigate={navigateService}
            {...sidebar}
          />
        </ServiceBody>
      ) : null}
      {visitedGateway ? (
        <GatewayPortalRoute
          ownerGeneration={portalOwner.generation}
          visible={service === 'event-gateway'}
          route={gatewayRoute}
          onNavigate={navigateService}
          {...sidebar}
        />
      ) : null}
    </div>
  );
  return (
    <SandboxFundingContext value={funding}>
      <PersonalSandboxHandoff value={takePersonalSandboxHandoff}>
        <ConsentDocuments value={consentDocuments}>
          <TaskPrefillReady value={!prefillWaitingForConsent}>{shell}</TaskPrefillReady>
        </ConsentDocuments>
      </PersonalSandboxHandoff>
    </SandboxFundingContext>
  );
}
function AgentApp({
  router,
  authEpoch,
  visible = true,
  sidebarCollapsed,
  onSidebarCollapsedChange,
  onServiceNavigate,
}: {
  readonly router: AppRouter;
  readonly authEpoch: number;
  readonly visible?: boolean;
  readonly sidebarCollapsed?: boolean;
  readonly onSidebarCollapsedChange?: (collapsed: boolean) => void;
  readonly onServiceNavigate?: (route: AppRoute) => void;
}) {
  const { state, signIn, signOut } = useAuth();
  const gate = useAccessGate();
  const client = useCmaClient();
  const creation = useCreationClient();
  const publicClient = usePublicClient();
  useEffect(() => {
    if (router.route.kind === 'operations' && state.status === 'checking') Operations.preload();
  }, [router.route.kind, state.status]);
  const [request, setRequest] = useState<{
    readonly owner: string;
    readonly value: CreationRequest;
  }>();
  const [hierarchyRevision, setHierarchyRevision] = useState(0);

  // Callback parameters never prove readiness. The original target verifies
  // the durable connection after a popup or explicit same-tab return.
  if (router.route.kind === 'connection_return') return <ConnectionReturnPage />;

  if (
    (router.route.kind === 'public_trigger' || router.route.kind === 'launch') &&
    publicClient !== undefined &&
    state.status !== 'error'
  ) {
    return (
      <ReferenceProvider
        key={state.status === 'authenticated' ? state.user.id : 'anonymous'}
        onNavigate={router.navigate}
      >
        <RouteBoundary route={router.route} fallback={<RouteLoading label="Loading" />}>
          <PublicJourney client={publicClient} route={router.route} onNavigate={router.navigate} />
        </RouteBoundary>
      </ReferenceProvider>
    );
  }

  if (gate.state === 'checking' || state.status === 'checking') {
    return <ShellLoading label="Signing you in" />;
  }
  if (state.status === 'error') return <IdentityError state={state} />;
  if (state.status === 'anonymous') {
    return (
      <RouteBoundary route={router.route} observeArrival={visible}>
        <SignInLanding
          legalTerms={state.legalTerms}
          onSignIn={() => signIn(taskPrefillSignInTarget() ?? window.location.pathname)}
        />
      </RouteBoundary>
    );
  }
  return (
    <ReferenceProvider key={state.user.id} onNavigate={router.navigate}>
      <Console
        key={state.user.id}
        user={state.user}
        authEpoch={authEpoch}
        visible={visible}
        route={router.route}
        onNavigate={router.navigate}
        hierarchyRevision={hierarchyRevision}
        sidebarCollapsed={sidebarCollapsed}
        onSidebarCollapsedChange={onSidebarCollapsedChange}
        onServiceNavigate={onServiceNavigate}
        onCreate={
          creation === undefined
            ? undefined
            : (value) => {
                if (
                  value.kind === 'new_agent' &&
                  !('workspaceId' in value) &&
                  !('sandboxId' in value)
                ) {
                  setRequest(undefined);
                  router.navigate({ kind: 'home' });
                } else setRequest({ owner: state.user.id, value });
              }
        }
        onSignOut={() => {
          setRequest(undefined);
          void signOut();
        }}
      />
      <Presence>
        {request === undefined ||
        request.owner !== state.user.id ||
        creation === undefined ||
        state.user.visitor ||
        !state.user.capabilities.includes('use_own_sandboxes') ? null : (
          <RouteBoundary
            route={router.route}
            focus={false}
            managesTitle={false}
            observeArrival={false}
            fallback={<RouteLoading label="Loading creation form" />}
          >
            <CreationFlow
              key={state.user.id}
              viewerId={state.user.id}
              request={request.value}
              client={client}
              catalog={creation}
              canCreateSandbox={state.user.capabilities.includes('create_sandbox')}
              onClose={() => setRequest(undefined)}
              onChanged={() => setHierarchyRevision((value) => value + 1)}
              onCreated={(route) => {
                setRequest(undefined);
                setHierarchyRevision((value) => value + 1);
                router.navigate(route);
              }}
            />
          </RouteBoundary>
        )}
      </Presence>
    </ReferenceProvider>
  );
}
