import { startTransition, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { isBotRoute, type AppRoute } from '../routing/routes';
import { GatewayPortalRoute, Operations, OperationsRoute } from '../ConsolePages';
import { gatewayPortalModule } from '../services/gatewayPortalModule';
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

const operationsCommandModule = {
  preload() {
    OperationsRoute.preload();
    Operations.preload();
  },
  // OperationsRoute renders the resolved module directly.
  isLoaded: () => OperationsRoute.getModule() !== undefined && Operations.getModule() !== undefined,
};

const gatewayCommandModule = {
  preload: GatewayPortalRoute.preload,
  isLoaded: () => GatewayPortalRoute.getModule() !== undefined && gatewayPortalModule.isLoaded(),
};

function commandRouteModule(route: AppRoute) {
  if (route.kind === 'operations') return operationsCommandModule;
  if (route.kind === 'event_gateway' || isBotRoute(route)) return gatewayCommandModule;
}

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
  useEffect(() => {
    // Opening global navigation is intent to cross services. Prepare the shared
    // Gateway shell alongside the menu; no route data is read until navigation.
    if (open && enabled) gatewayCommandModule.preload();
  }, [open, enabled]);
  const navigate = useCallback(
    (route: AppRoute) => {
      sidebar?.onNavigate?.();
      const module = commandRouteModule(route);
      // Cold destinations retain the current page while importing. A loaded
      // destination can commit in this event without an extra scheduling frame.
      if (module && !module.isLoaded()) startTransition(() => onNavigate(route));
      else onNavigate(route);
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
        onPrepareNavigate: (route) => commandRouteModule(route)?.preload(),
        onOpenEnvironments,
        onNewAgent,
        canOpenTriggers,
        canOpenOperations,
        onAppearance: setAppearance,
      }),
    [navigation, navigate, onOpenEnvironments, onNewAgent, canOpenTriggers, canOpenOperations],
  );
  if (!enabled || !opened) return null;
  // The menu owns route handoff; ordinary dismissal keeps the shared exit motion.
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
