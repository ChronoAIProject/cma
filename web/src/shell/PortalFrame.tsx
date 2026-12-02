import type { ReactNode } from 'react';
import { useAuth } from '../auth/context';
import { ProfileMenu } from '../profile/ProfileMenu';
import { routePath, type AppRoute } from '../routing/routes';
import { serviceFor } from '../services/ServiceMenu';
import { AppFrame } from './AppFrame';
import { Sidebar, type SidebarNewAgent } from './Sidebar';

/** All portals share the same frame, brand, navigation switch and account controls. */
export function PortalFrame({
  route,
  onNavigate,
  navigation,
  createAction,
  children,
  landing = false,
  fullWidth = false,
  sidebarCollapsed,
  onSidebarCollapsedChange,
}: {
  readonly route: AppRoute;
  readonly onNavigate: (route: AppRoute) => void;
  readonly navigation?: ReactNode;
  readonly createAction?: SidebarNewAgent;
  readonly children: ReactNode;
  readonly landing?: boolean;
  readonly fullWidth?: boolean;
  readonly sidebarCollapsed: boolean;
  readonly onSidebarCollapsedChange: (collapsed: boolean) => void;
}) {
  const { state, signOut, signIn } = useAuth();
  const navigationLocked = landing || route.kind === 'home';
  const gateway = serviceFor(route) === 'event_gateway';
  const Content = gateway ? 'main' : 'div';
  const mainContent = gateway
    ? {
        id: route.kind === 'event_gateway' ? 'event-gateway-main' : 'event-gateway-consumers-main',
        path: routePath(route),
      }
    : undefined;
  return (
    <AppFrame
      mainContent={mainContent}
      phoneTitle={
        landing || route.kind === 'home'
          ? 'ChronoAI Managed Agent'
          : gateway
            ? 'Event Gateway'
            : 'Agent Manager'
      }
      detailsOpen={false}
      sidebarCollapsed={sidebarCollapsed}
      sidebarLocked={navigationLocked}
      onSidebarCollapsedChange={onSidebarCollapsedChange}
      sidebar={({ collapsed, onToggle, onNavigate: closeNavigation }) => (
        <Sidebar
          collapsed={collapsed}
          onToggleCollapsed={navigationLocked ? undefined : onToggle}
          route={route}
          onNavigate={(next) => {
            closeNavigation();
            onNavigate(next);
          }}
          navigation={navigation}
          newAgent={createAction}
          account={
            state.status === 'authenticated' ? (
              <ProfileMenu
                user={state.user}
                collapsed={collapsed}
                onNavigate={(next) => {
                  if (next.kind !== 'usage') closeNavigation();
                  onNavigate(next);
                }}
                onSignOut={() => void signOut()}
              />
            ) : (
              <button
                type="button"
                className="sidebar__sign-in"
                title="Sign in"
                aria-label="Sign in"
                onClick={() => void signIn('/agent-manager')}
              >
                {collapsed ? '→' : 'Sign in'}
              </button>
            )
          }
        />
      )}
      center={
        <Content
          id={mainContent?.id}
          tabIndex={gateway ? -1 : undefined}
          aria-label={gateway ? 'Event Gateway' : undefined}
          className={landing || route.kind === 'home' ? 'portal-home' : 'service-page'}
          data-layout={fullWidth ? 'workspace' : undefined}
        >
          {children}
        </Content>
      }
    />
  );
}
