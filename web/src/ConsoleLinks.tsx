import { routeDefinitions } from './routing/routeDefinitions';
import type { SidebarLink } from './shell/Sidebar';
import { IconGoalOutline16, IconFolderOpenOutline16 } from './ui/icons';
export function consoleLinks(triggers: boolean, documents: boolean): SidebarLink[] {
  return [
    ...(documents
      ? [
          {
            id: 'artifacts',
            label: routeDefinitions.artifacts.search.label,
            icon: <IconFolderOpenOutline16 />,
            route: { kind: 'artifacts' } as const,
          },
        ]
      : []),
    ...(triggers
      ? [
          {
            id: 'triggers',
            label: routeDefinitions.triggers.search.label,
            icon: <IconGoalOutline16 />,
            route: { kind: 'triggers' } as const,
          },
        ]
      : []),
  ];
}
