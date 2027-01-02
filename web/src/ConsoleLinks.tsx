import { isBotRoute, type AppRoute } from './routing/routes';
import type { SidebarLink } from './shell/Sidebar';
import { notificationCopy } from './vocabulary/notificationCopy';
import {
  IconAgentPresetOutline16,
  IconBellOutline16,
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
    notifications,
    unreadNotifications,
  }: {
    readonly triggers?: boolean;
    readonly artifacts?: boolean;
    readonly operations?: boolean;
    readonly notifications?: boolean;
    readonly unreadNotifications?: number;
  },
): SidebarLink[] {
  const gateway = route.kind === 'event_gateway' || isBotRoute(route);
  const copy = notificationCopy();
  return [
    ...(notifications
      ? [
          {
            id: 'notifications',
            label: copy.inbox,
            lang: copy.lang,
            accessibleLabel:
              unreadNotifications === undefined ? undefined : copy.bellLabel(unreadNotifications),
            icon: <IconBellOutline16 />,
            route: { kind: 'notifications' } as const,
            current: route.kind === 'notifications',
            badge: unreadNotifications,
          },
        ]
      : []),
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
