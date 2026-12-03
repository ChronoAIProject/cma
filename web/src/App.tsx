import { focusTarget } from './ui/focus';
import { Console } from './Console';
import { EventGatewayPortal } from './ConsolePages';
import { ConnectionReturnPage } from './connections/ConnectionReturnPage';
import { useAuth } from './auth/context';
import { BrandLoading } from './landing/LandingCharacter';
import { ShellLoading } from './ui/Skeleton';
import { SignInLanding } from './landing/SignInLanding';
import { legalTermsOf, type LegalTerms } from './auth/types';
import { LegalConsentDialog } from './auth/LegalConsentDialog';
import { ConsentDocuments } from './auth/ConsentDocuments';
import { lazyRoute } from './routing/lazyRoute';
import { RouteBoundary, RouteContentBoundary, RouteLoading } from './routing/RouteBoundary';
import { RouteNavigation } from './routing/RouteNavigation';
import { isBotRoute, parseRoute, routePath, useAppRouter } from './routing/routes';
import './styles/tokens.css';
import './styles/design-platform.css';
import './styles/effects-typography.css';
import './styles/scrollbar.css';
import './styles/shiki.css';
import './styles/base.css';
import './styles/components.css';
import './AppError.css';
import { lazy, Suspense, useCallback, useLayoutEffect, useRef, useState } from 'react';
import { Presence } from './ui/Presence';
import { IdentityNotice, IdentityError } from './auth/IdentityNotice';
import { useCmaClient, useCreationClient, usePublicClient } from './api/context';
import type { CreationRequest } from './create/CreationFlow';
import { ReferenceProvider } from './profiles/ReferenceLink';
import { retainFatherDraftForSignIn } from './bots/fatherDraft';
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

import type { AppRouter, AppRoute } from './routing/routes';
import { ServiceBody } from './services/ServiceBody';
import { useReportOwner } from './usage/metrics/reportOwner';
import { PortalFrame } from './shell/PortalFrame';
import { AccountDeletionPage } from './profile/AccountDeletionPage';
import { QueryIdentityProvider } from './data/QueryIdentityProvider';

const AUTHENTICATED_HOME_ROUTE: AppRoute = { kind: 'agent_manager' };
const QueryDevtools =
  import.meta.env.DEV && import.meta.env.MODE !== 'fixtures'
    ? lazy(() => import('./data/QueryDevtools'))
    : null;

export function App() {
  const browserRouter = useAppRouter();
  const { state: identity } = useAuth();
  const identityScope =
    identity.status === 'authenticated'
      ? JSON.stringify([
          identity.user.id,
          identity.user.visitor,
          [...identity.user.capabilities].sort(),
        ])
      : identity.status;
  const [scope, setScope] = useState({ identity: identityScope, epoch: 0 });
  if (scope.identity !== identityScope)
    setScope({ identity: identityScope, epoch: scope.epoch + 1 });
  return (
    <QueryIdentityProvider epoch={scope.epoch}>
      <RouteNavigation route={browserRouter.route} backgroundRoute={browserRouter.backgroundRoute}>
        <AppContent browserRouter={browserRouter} authEpoch={scope.epoch} />
      </RouteNavigation>
      {QueryDevtools && (
        <Suspense fallback={null}>
          <QueryDevtools />
        </Suspense>
      )}
    </QueryIdentityProvider>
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
  const usageOpen = browserRouter.route.kind === 'usage';
  const [visitedUsage, setVisitedUsage] = useState(usageOpen);
  if (usageOpen && !visitedUsage) setVisitedUsage(true);
  const usageDialog =
    identity.status === 'authenticated' && (usageOpen || visitedUsage) ? (
      <RouteBoundary route={{ kind: 'usage' }} focus={false}>
        <UsageDialog
          key={identity.user.id}
          client={client.usageViews}
          principal={usageOwner}
          open={usageOpen}
          appearanceNotice={browserRouter.usageAppearanceNotice}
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
        checkingFallback={publicJourney ? <BrandLoading label="Checking the terms" /> : undefined}
        onSignOut={() => {
          if (browserRouter.route.kind === 'public_trigger') {
            const intent = readIntent(routePath(browserRouter.route));
            if (intent && !intent.submitted) forgetIntent(intent.id);
          }
          void signOut();
        }}
      >
        {consentContent}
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
    router.navigate(next.kind === 'agent_manager' ? lastAgentRoute : next);
  const shell = (
    <div className="service-shell">
      <IdentityNotice />
      {accountContent}
      {home ? (
        <ServiceBody>
          <PortalFrame route={router.route} onNavigate={navigateService} {...sidebar}>
            <HomeLanding router={router} />
          </PortalFrame>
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
      {/* A mounted boundary lets command transitions retain the current page
          while the first Gateway module loads, without a timed fallback reveal. */}
      <RouteContentBoundary
        resetKey={routePath(gatewayRoute)}
        visible={service === 'event-gateway'}
        fallback={
          <ServiceBody visible={service === 'event-gateway'}>
            <main className="service-page" data-layout="workspace">
              <ShellLoading label="Loading Event Gateway" />
            </main>
          </ServiceBody>
        }
      >
        {visitedGateway ? (
          identity.status === 'checking' ? (
            <ServiceBody visible={service === 'event-gateway'}>
              <main className="service-page" data-layout="workspace">
                <ShellLoading label="Signing you in" />
              </main>
            </ServiceBody>
          ) : (
            <EventGatewayPortal
              key={`event-gateway:${portalOwner.generation}`}
              visible={service === 'event-gateway'}
              route={gatewayRoute}
              onNavigate={navigateService}
              {...sidebar}
            />
          )
        ) : null}
      </RouteContentBoundary>
    </div>
  );
  return <ConsentDocuments value={consentDocuments}>{shell}</ConsentDocuments>;
}
function HomeLanding({ router }: { readonly router: AppRouter }) {
  const { state, signIn } = useAuth();
  if (state.status === 'checking') return <BrandLoading />;
  return (
    <SignInLanding
      legalTerms={legalTermsOf(state)}
      onSignIn={async (returnTo = '/agent-manager') => {
        if (state.status === 'authenticated') router.navigate(parseRoute(returnTo));
        else {
          retainFatherDraftForSignIn();
          await signIn(returnTo);
        }
      }}
    />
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
  const client = useCmaClient();
  const creation = useCreationClient();
  const publicClient = usePublicClient();
  const [request, setRequest] = useState<{
    readonly owner: string;
    readonly value: CreationRequest;
  }>();
  const [hierarchyRevision, setHierarchyRevision] = useState(0);

  // Callback parameters never prove readiness. The original target verifies
  // the durable connection after a popup or explicit same-tab return.
  if (window.location.pathname === '/connection-return') {
    return <ConnectionReturnPage />;
  }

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
        <RouteBoundary route={router.route} fallback={<BrandLoading />}>
          <PublicJourney client={publicClient} route={router.route} onNavigate={router.navigate} />
        </RouteBoundary>
      </ReferenceProvider>
    );
  }

  if (state.status === 'checking') {
    return <ShellLoading label="Signing you in" />;
  }
  if (state.status === 'error') return <IdentityError state={state} />;
  if (state.status === 'anonymous') {
    return (
      <PortalFrame
        route={router.route}
        onNavigate={onServiceNavigate ?? router.navigate}
        sidebarCollapsed={sidebarCollapsed ?? false}
        onSidebarCollapsedChange={onSidebarCollapsedChange ?? (() => {})}
        landing
      >
        <SignInLanding
          legalTerms={state.legalTerms}
          onSignIn={async (returnTo) => {
            retainFatherDraftForSignIn();
            await signIn(
              returnTo ??
                (router.route.kind === 'home' ? '/agent-manager' : window.location.pathname),
            );
          }}
        />
      </PortalFrame>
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
                  requestAnimationFrame(() =>
                    focusTarget(document.querySelector<HTMLTextAreaElement>('.task-home textarea')),
                  );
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
