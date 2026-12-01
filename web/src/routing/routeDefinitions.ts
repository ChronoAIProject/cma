import { routePath, type AppRoute } from './routes';

interface RouteDefinition {
  readonly title?: string;
  readonly search?: { readonly id: string; readonly label: string };
  readonly service?: 'event_gateway';
  readonly nav?: 'artifacts' | 'triggers';
}

export const routeDefinitions = {
  home: {},
  agent_manager: { search: { id: 'agent-manager', label: 'Agent Manager' } },
  artifacts: { nav: 'artifacts', search: { id: 'artifacts', label: 'Artifacts' } },
  document: { nav: 'artifacts' },
  event_gateway: {
    service: 'event_gateway',
    search: { id: 'event-gateway', label: 'Event Gateway' },
  },
  docs: { search: { id: 'docs', label: 'Docs' } },
  sandbox: { title: 'inherit' },
  workspace: {},
  agent: {},
  agent_share: {},
  inventory: {},
  bots: { service: 'event_gateway' },
  bot_new: { service: 'event_gateway' },
  bot: { service: 'event_gateway' },
  profiles: {},
  event_worker_profiles: {},
  event_worker_profile: {},
  profile: {},
  marketplace: {},
  marketplace_profile: {},
  triggers: { nav: 'triggers', search: { id: 'triggers', label: 'Triggers' } },
  trigger: { nav: 'triggers' },
  trigger_embed: { nav: 'triggers' },
  public_trigger: {},
  launch: {},
  operations: { search: { id: 'operations', label: 'Operations' } },
  usage: { title: 'Your usage' },
  account_deletion: {},
  not_found: { title: 'Page not found' },
} satisfies Record<AppRoute['kind'], RouteDefinition>;

export function routeDefinition(route: AppRoute): RouteDefinition {
  return routeDefinitions[route.kind];
}

export function isCurrentRoute(route: AppRoute, destination: AppRoute): boolean {
  const { nav } = routeDefinition(route);
  return (
    routePath(route) === routePath(destination) ||
    (nav !== undefined && routeDefinition(destination).nav === nav)
  );
}

export type SearchRouteKind = {
  [K in AppRoute['kind']]: (typeof routeDefinitions)[K] extends { search: object } ? K : never;
}[AppRoute['kind']];
