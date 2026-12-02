import { useCallback, useContext, useMemo, useState } from 'react';
import type { AppRoute } from '../routing/routes';
import { lazyRoute } from '../routing/lazyRoute';
import { RouteContentBoundary, RouteLoading } from '../routing/RouteBoundary';
import { setAppearance } from '../theme/appearance';
import { useCommandShortcut } from './useCommandShortcut';
import { shellCommands } from './commands';
import type { NavigationState } from './navigation';
import { SidebarContext } from './sidebarContext';

const CommandMenu = lazyRoute(() =>
  import('./CommandMenu').then((module) => ({ default: module.CommandMenu })),
);

/**
 * The console's command menu: its ⌘K shortcut and its entries, built from
 * the navigation the console has already read.
 */
export function ShellCommandMenu({
  open,
  onOpenChange,
  enabled,
  navigation,
  onNavigate,
  onOpenEnvironments,
  onNewAgent,
  canOpenTriggers,
  canOpenOperations,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  /** Visitors get no command menu and no shortcut. */
  readonly enabled: boolean;
  readonly navigation: NavigationState;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onOpenEnvironments: () => void;
  readonly onNewAgent?: () => void;
  readonly canOpenTriggers: boolean;
  readonly canOpenOperations: boolean;
}) {
  const sidebar = useContext(SidebarContext);
  const navigate = useCallback(
    (route: AppRoute) => {
      sidebar?.onNavigate?.();
      onNavigate(route);
    },
    [onNavigate, sidebar],
  );
  const toggle = useCallback(() => onOpenChange(!open), [onOpenChange, open]);
  useCommandShortcut(toggle, enabled);
  const [opened, setOpened] = useState(open);
  if (open && !opened) setOpened(true);
  const commands = useMemo(
    () =>
      shellCommands({
        items: navigation.status === 'ready' ? navigation.items : [],
        onNavigate: navigate,
        onOpenEnvironments,
        onNewAgent,
        canOpenTriggers,
        canOpenOperations,
        onAppearance: setAppearance,
      }),
    [navigation, navigate, onOpenEnvironments, onNewAgent, canOpenTriggers, canOpenOperations],
  );
  if (!enabled || !opened) return null;
  // Keep the loaded menu mounted so it can restore focus and run a route command after exit.
  return (
    <RouteContentBoundary
      resetKey="command-menu"
      visible={open}
      fallback={open && <RouteLoading label="Loading command menu" />}
    >
      <CommandMenu open={open} onClose={() => onOpenChange(false)} commands={commands} />
    </RouteContentBoundary>
  );
}
