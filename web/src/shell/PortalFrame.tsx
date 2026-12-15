import { useId, type ReactNode } from 'react';
import { useAuth } from '../auth/context';
import { useAccessGate } from '../auth/useAccessGate';
import { consoleLinks } from '../ConsoleLinks';
import { canOpenOperations } from '../operator/capabilities';
import { ProfileMenu } from '../profile/ProfileMenu';
import { RouteBoundary } from '../routing/RouteBoundary';
import { isBotRoute, routePath, type AppRoute } from '../routing/routes';
import { AppFrame } from './AppFrame';
import { Sidebar, type SidebarNewAgent } from './Sidebar';

/** All portals share the frame, brand, service links and account controls. */
export function PortalFrame({
  route,
  onNavigate,
  navigation,
  createAction,
  children,
  fullWidth = false,
  sidebarCollapsed,
  onSidebarCollapsedChange,
}: {
  readonly route: AppRoute;
  readonly onNavigate: (route: AppRoute) => void;
  readonly navigation?: ReactNode;
  readonly createAction?: SidebarNewAgent;
  readonly children: ReactNode;
  readonly fullWidth?: boolean;
  readonly sidebarCollapsed: boolean;
  readonly onSidebarCollapsedChange: (collapsed: boolean) => void;
}) {
  const { state, signOut, signIn } = useAuth();
  const gate = useAccessGate();
  const user = gate.canRead && state.status === 'authenticated' ? state.user : undefined;
  const navigationLocked = route.kind === 'home';
  const gateway = route.kind === 'event_gateway' || isBotRoute(route);
  const mainId = useId();
  const Content = gateway ? 'main' : 'div';
  return (
    <AppFrame
      phoneTitle={
        route.kind === 'home'
          ? 'ChronoAI Managed Agent'
          : gateway
            ? 'Event Gateway'
            : 'Agent Manager'
      }
      detailsOpen={false}
      mainContent={gateway ? { id: mainId, path: routePath(route) } : undefined}
      sidebarCollapsed={sidebarCollapsed}
      sidebarLocked={navigationLocked}
      onSidebarCollapsedChange={onSidebarCollapsedChange}
      sidebar={({ collapsed, onToggle, onNavigate: closeNavigation }) => (
        <Sidebar
          collapsed={collapsed}
          onToggleCollapsed={navigationLocked ? undefined : onToggle}
          links={consoleLinks(route, {
            operations: user !== undefined && canOpenOperations(user.capabilities),
          })}
          onNavigate={(next) => {
            closeNavigation();
            onNavigate(next);
          }}
          navigation={navigation}
          newAgent={createAction}
          showTheme={user !== undefined}
          account={
            user !== undefined ? (
              <ProfileMenu
                user={user}
                collapsed={collapsed}
                onNavigate={(next) => {
                  if (next.kind !== 'usage') closeNavigation();
                  onNavigate(next);
                }}
                onSignOut={() => void signOut()}
              />
            ) : gate.state === 'sign_in_required' ? (
              <button
                type="button"
                className="sidebar__sign-in"
                title="Sign in"
                aria-label="Sign in"
                onClick={() => void signIn('/agent-manager')}
              >
                {collapsed ? '→' : 'Sign in'}
              </button>
            ) : undefined
          }
        />
      )}
      center={
        <Content
          id={gateway ? mainId : undefined}
          tabIndex={gateway ? -1 : undefined}
          className={route.kind === 'home' ? 'portal-home' : 'service-page'}
          data-layout={fullWidth ? 'workspace' : undefined}
        >
          <RouteBoundary route={route}>{children}</RouteBoundary>
        </Content>
      }
    />
  );
}
