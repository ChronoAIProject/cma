import type { User } from './auth/types';
import type { AppRoute, AppRouter } from './routing/routes';
import type { CreateAction } from './ResourceActions';

export interface ConsoleProps {
  readonly user: User;
  readonly authEpoch?: number;
  readonly visible?: boolean;
  readonly sidebarCollapsed?: boolean;
  readonly onSidebarCollapsedChange?: (collapsed: boolean) => void;
  readonly onServiceNavigate?: (route: AppRoute) => void;
  readonly route: AppRoute;
  readonly routeFocus?: AppRouter['focus'];
  readonly onSignOut: () => void;
  readonly onNavigate: AppRouter['navigate'];
  readonly onCreate?: (action: CreateAction) => void;
  readonly hierarchyRevision?: number;
}
