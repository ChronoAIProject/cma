import { isBotRoute, type AppRoute } from './routing/routes';
import type { SidebarLink } from './shell/Sidebar';
import {
  IconAgentPresetOutline16,
  IconBranchOutline16,
  IconFolderOpenOutline16,
  IconGoalOutline16,
  IconSettingsOutline16,
} from './ui/icons';

export function navigateFromSidebar(navigate: (route: AppRoute) => void, closeSidebar: () => void) {
  return (route: AppRoute) => {
    if (route.kind !== 'usage') closeSidebar();
    navigate(route);
  };
}

export function consoleLinks(
  route: AppRoute,
  {
    triggers,
    artifacts,
    operations,
  }: {
    readonly triggers?: boolean;
    readonly artifacts?: boolean;
    readonly operations?: boolean;
  },
): SidebarLink[] {
  const gateway = route.kind === 'event_gateway' || isBotRoute(route);
  return [
    ...(gateway
      ? [
          {
            id: 'agent_manager',
            label: 'Agent Manager',
            icon: <IconAgentPresetOutline16 />,
            route: { kind: 'agent_manager' } as const,
            current: false,
          },
        ]
      : []),
    ...(artifacts
      ? [
          {
            id: 'artifacts',
            label: 'Artifacts',
            icon: <IconFolderOpenOutline16 />,
            route: { kind: 'artifacts' } as const,
            current: route.kind === 'artifacts' || route.kind === 'document',
          },
        ]
      : []),
    ...(triggers
      ? [
          {
            id: 'triggers',
            label: 'Triggers',
            icon: <IconGoalOutline16 />,
            route: { kind: 'triggers' } as const,
            current:
              route.kind === 'triggers' ||
              route.kind === 'trigger' ||
              route.kind === 'trigger_embed',
          },
        ]
      : []),
    ...(operations
      ? [
          {
            id: 'operations',
            label: 'Operations',
            icon: <IconSettingsOutline16 />,
            route: { kind: 'operations' } as const,
            current: route.kind === 'operations',
          },
        ]
      : []),
    {
      id: 'event_gateway',
      label: 'Event Gateway',
      icon: <IconBranchOutline16 />,
      route: { kind: 'event_gateway' },
      current: gateway,
    },
  ];
}
