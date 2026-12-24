import type { User } from './auth/types';
import type { AppRoute, AppRouter } from './routing/routes';
import type { CreateAction } from './ResourceActions';
import type { useConsoleNavigation } from './data/navigation';
import type { useConsoleAgentAccess } from './resources/consoleAgentAccess';
import type { useConsoleScope } from './resources/useConsoleScope';
import type { useDeletionNoticeReconciliation } from './useDeletionNoticeReconciliation';

export interface ConsoleProps {
  readonly user: User;
  readonly authEpoch?: number;
  readonly visible?: boolean;
  readonly sidebarCollapsed?: boolean;
  readonly onSidebarCollapsedChange?: (collapsed: boolean) => void;
  readonly onServiceNavigate?: (route: AppRoute) => void;
  readonly route: AppRoute;
  readonly onSignOut: () => void;
  readonly onNavigate: AppRouter['navigate'];
  readonly onCreate?: (action: CreateAction) => void;
  readonly hierarchyRevision?: number;
}

export type ConsoleAgentProps = ConsoleProps &
  Pick<ReturnType<typeof useDeletionNoticeReconciliation>, 'settlements' | 'selectedRetired'> & {
    readonly retirementPending?: boolean;
  };

export type ConsoleContentProps = Omit<ConsoleAgentProps, 'hierarchyRevision'> & {
  readonly scope: ReturnType<typeof useConsoleScope>;
  readonly access: ReturnType<typeof useConsoleAgentAccess>;
  readonly hierarchy: ReturnType<typeof useConsoleNavigation>;
};
