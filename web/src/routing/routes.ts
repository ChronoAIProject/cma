import { createRootRoute, createRoute, type AnyRoute } from '@tanstack/react-router';
import type { SearchPatch } from './addressSearch';
import { choice, pageSearch, text, type OldTabs } from './search';
import { accountUsageFilters, operationsUsageFilters } from './usageFilters';

/*
 * Every address, declared once and without its component, so that any feature may use it.
 * The order does not matter: a fixed part of a path wins over a parameter.
 */

declare module '@tanstack/react-router' {
  interface StaticDataRouteOption {
    readonly kind: AppRoute['kind'];
    /** The page title until the page has a name of its own. */
    readonly title: string;
    /** Fields the page has besides the parameters in its path. */
    readonly fields?: Readonly<Record<string, string | boolean>>;
    /** The page gets the address it was opened with instead of parameters. */
    readonly keepsAddress?: true;
    /** The address changes once the page shows, because sign-in cannot return to a fragment. */
    readonly oldTabs?: OldTabs;
  }
}

type Params = Readonly<Record<string, string>>;

/** An address with a value the page does not know is not that page: `parse` gives false. */
function accept<Accepted extends Params>(allowed: { readonly [Name in keyof Accepted]?: RegExp }) {
  const accepts = ([name, value]: [string, string]) =>
    !['.', '..'].includes(value) && !value.includes('/') && (allowed[name] ?? /^/).test(value);
  return {
    params: {
      // The patterns are the check of every value the page accepts.
      parse: (params: Readonly<Record<keyof Accepted, string>>): Accepted | false =>
        Object.entries<string>(params).every(accepts) && (params as Accepted),
    },
  };
}

const root = createRootRoute({ staticData: { kind: 'not_found', title: 'Page not found' } });
const getParentRoute = () => root;

const sandboxTabs: OldTabs = {
  activity: { tab: 'overview', hash: 'progress' },
  access: { tab: 'tools', hash: '' },
  workspaces: { tab: 'machine', hash: 'workspaces' },
};
const operationsTabs: OldTabs = {
  usage: { tab: 'sandboxes', section: '', item: '', hash: '' },
  warm_pools: { tab: 'settings', section: 'warm-pools', item: '', hash: '' },
  effective_config: { tab: 'settings', section: 'service-configuration', item: '', hash: '' },
};

export const homeRoute = createRoute({
  getParentRoute,
  path: '/',
  staticData: { kind: 'home', title: 'CMA' },
});
export const agentManagerRoute = createRoute({
  getParentRoute,
  path: '/agent-manager',
  staticData: { kind: 'agent_manager', title: 'Agent Manager' },
});
export const agentShareRoute = createRoute({
  getParentRoute,
  path: '/agent-manager/share/$shareId',
  ...accept<{ shareId: string }>({}),
  staticData: { kind: 'agent_share', title: 'Shared Agent' },
});
export const agentsRoute = createRoute({
  getParentRoute,
  path: '/agents',
  staticData: { kind: 'inventory', title: 'Agents' },
});
export const sharedAgentsRoute = createRoute({
  getParentRoute,
  path: '/shared/agents',
  staticData: { kind: 'inventory', title: 'Agents', fields: { shared: true } },
});
export const organizationAgentsRoute = createRoute({
  getParentRoute,
  path: '/organizations/$organization/agents',
  ...accept<{ organization: string }>({}),
  staticData: { kind: 'inventory', title: 'Agents' },
});
export const agentRoute = createRoute({
  getParentRoute,
  path: '/agents/$agentId',
  ...accept<{ agentId: string }>({}),
  staticData: { kind: 'agent', title: 'Agent' },
});
export const sandboxRoute = createRoute({
  getParentRoute,
  path: '/sandboxes/$sandboxId',
  ...accept<{ sandboxId: string }>({}),
  ...pageSearch({ tab: choice('overview', 'tools', 'machine') }, sandboxTabs),
  staticData: { kind: 'sandbox', title: 'Sandbox', oldTabs: sandboxTabs },
});
export const workspaceRoute = createRoute({
  getParentRoute,
  path: '/workspaces/$workspaceId',
  ...accept<{ workspaceId: string }>({}),
  staticData: { kind: 'workspace', title: 'Workspace' },
});
export const artifactsRoute = createRoute({
  getParentRoute,
  path: '/artifacts',
  staticData: { kind: 'artifacts', title: 'Artifacts' },
});
export const documentRoute = createRoute({
  getParentRoute,
  path: '/artifacts/$documentId',
  ...accept<{ documentId: string }>({ documentId: /^doc_[a-f0-9]{32}$/ }),
  staticData: { kind: 'document', title: 'Artifact' },
});
export const eventGatewayRoute = createRoute({
  getParentRoute,
  path: '/event-gateway',
  staticData: { kind: 'event_gateway', title: 'Event Gateway' },
});
export const botsRoute = createRoute({
  getParentRoute,
  path: '/bots',
  staticData: { kind: 'bots', title: 'Consumers' },
});
export const newBotRoute = createRoute({
  getParentRoute,
  path: '/bots/new',
  // The draft of a setup link. The form takes it out of the address.
  ...pageSearch({ setup: text() }),
  staticData: { kind: 'bot_new', title: 'New consumer' },
});
export const botRoute = createRoute({
  getParentRoute,
  path: '/bots/$botId',
  ...accept<{ botId: string }>({}),
  staticData: { kind: 'bot', title: 'Consumer' },
});
export const triggersRoute = createRoute({
  getParentRoute,
  path: '/triggers/manage',
  staticData: { kind: 'triggers', title: 'CMA Trigger' },
});
export const triggerRoute = createRoute({
  getParentRoute,
  path: '/triggers/manage/$triggerId',
  ...accept<{ triggerId: string }>({}),
  staticData: { kind: 'trigger', title: 'CMA Trigger' },
});
export const triggerEmbedRoute = createRoute({
  getParentRoute,
  path: '/triggers/manage/$triggerId/embed',
  ...accept<{ triggerId: string }>({}),
  staticData: { kind: 'trigger_embed', title: 'CMA Trigger embed' },
});
export const publicTriggerRoute = createRoute({
  getParentRoute,
  path: '/t/$publicId',
  ...accept<{ publicId: string }>({}),
  staticData: { kind: 'public_trigger', title: 'CMA Trigger' },
});
export const placedTriggerRoute = createRoute({
  getParentRoute,
  path: '/t/$publicId/$placementId',
  ...accept<{ publicId: string; placementId: string }>({}),
  staticData: { kind: 'public_trigger', title: 'CMA Trigger' },
});
export const launchRoute = createRoute({
  getParentRoute,
  path: '/launches/$launchId',
  ...accept<{ launchId: string }>({}),
  staticData: { kind: 'launch', title: 'Launch' },
});
export const operationsRoute = createRoute({
  getParentRoute,
  path: '/operations',
  ...pageSearch(
    {
      tab: choice('sandboxes', 'settings', 'activity'),
      // Platform settings know their sections, items and `setting-` anchors.
      section: text(),
      item: text(),
      ...operationsUsageFilters,
    },
    operationsTabs,
  ),
  staticData: { kind: 'operations', title: 'Operations', oldTabs: operationsTabs },
});
export const usageRoute = createRoute({
  getParentRoute,
  path: '/usage',
  ...pageSearch(accountUsageFilters),
  staticData: { kind: 'usage', title: 'Your usage' },
});
export const accountDeletionRoute = createRoute({
  getParentRoute,
  path: '/account/deletion',
  staticData: { kind: 'account_deletion', title: 'Account deletion' },
});
export const connectionReturnRoute = createRoute({
  getParentRoute,
  path: '/connection-return',
  staticData: { kind: 'connection_return', title: 'Returning to CMA' },
});
export const docsRoute = createRoute({
  getParentRoute,
  path: '/docs',
  staticData: { kind: 'docs', title: 'Documentation' },
});
export const docsTopicRoute = createRoute({
  getParentRoute,
  path: '/docs/$view',
  ...accept<{ view: HelpTopic }>({
    view: /^(start-a-task|environments-and-capacity|recover-and-continue|find-your-outputs)$/,
  }),
  staticData: { kind: 'docs', title: 'Documentation' },
});
export const protocolRoute = createRoute({
  getParentRoute,
  path: '/docs/event-gateway',
  staticData: {
    kind: 'docs',
    title: 'Documentation',
    fields: { view: 'event_gateway_protocol' },
  },
});

/*
 * Every address of the retired Profile and Marketplace pages opens one notice.
 * Sign-in returns to only some of them, so the page keeps the address.
 */
const retired = {
  staticData: { kind: 'retired_profile', title: 'Profiles', keepsAddress: true },
} as const;
const retiredRoutes = [
  createRoute({ getParentRoute, path: '/profiles', ...retired }),
  createRoute({ getParentRoute, path: '/profiles/event-workers', ...retired }),
  createRoute({
    getParentRoute,
    path: '/profiles/event-workers/$profileId',
    ...accept<{ profileId: string }>({}),
    ...retired,
  }),
  createRoute({
    getParentRoute,
    path: '/profiles/$family/$profileId',
    ...accept<{ family: string; profileId: string }>({
      family: /^(agent|workspace|sandbox)-profiles$/,
    }),
    ...retired,
  }),
  createRoute({ getParentRoute, path: '/marketplace', ...retired }),
  createRoute({
    getParentRoute,
    path: '/marketplace/$family/$profileId',
    ...accept<{ family: string; profileId: string }>({ family: /^(agent|workspace|sandbox)$/ }),
    ...retired,
  }),
] as const;

const pages = [
  homeRoute,
  agentManagerRoute,
  agentShareRoute,
  agentsRoute,
  sharedAgentsRoute,
  organizationAgentsRoute,
  agentRoute,
  sandboxRoute,
  workspaceRoute,
  artifactsRoute,
  documentRoute,
  eventGatewayRoute,
  botsRoute,
  newBotRoute,
  botRoute,
  triggersRoute,
  triggerRoute,
  triggerEmbedRoute,
  publicTriggerRoute,
  placedTriggerRoute,
  launchRoute,
  operationsRoute,
  usageRoute,
  accountDeletionRoute,
  connectionReturnRoute,
  docsRoute,
  // Before the topics: `routePath` takes the first page that has the fields.
  protocolRoute,
  docsTopicRoute,
  ...retiredRoutes,
] as const;

export const routeTree = root.addChildren(pages);

/*
 * The rest of this file goes with the pages that still get a route as a prop. Links name an
 * address with `to` and `params` instead, and pages read their own parameters.
 */

export type HelpTopic =
  'start-a-task' | 'environments-and-capacity' | 'recover-and-continue' | 'find-your-outputs';
export type DocsView = HelpTopic | 'event_gateway_protocol';

/** One route for each of the kinds, so that a kind alone tells which fields a route has. */
type Page<Kind extends string, Fields = unknown> = Kind extends string
  ? { readonly kind: Kind } & Fields
  : never;

export type AppRoute =
  | Page<
      | 'home'
      | 'agent_manager'
      | 'artifacts'
      | 'event_gateway'
      | 'bots'
      | 'bot_new'
      | 'triggers'
      | 'operations'
      | 'usage'
      | 'account_deletion'
      | 'connection_return'
    >
  | { readonly kind: 'agent_share'; readonly shareId: string }
  | { readonly kind: 'inventory'; readonly shared?: undefined; readonly organization?: string }
  | { readonly kind: 'inventory'; readonly shared: true; readonly organization?: undefined }
  | { readonly kind: 'agent'; readonly agentId: string }
  | { readonly kind: 'sandbox'; readonly sandboxId: string }
  | { readonly kind: 'workspace'; readonly workspaceId: string }
  | { readonly kind: 'document'; readonly documentId: string }
  | { readonly kind: 'bot'; readonly botId: string }
  | Page<'trigger' | 'trigger_embed', { readonly triggerId: string }>
  | { readonly kind: 'public_trigger'; readonly publicId: string; readonly placementId?: string }
  | { readonly kind: 'launch'; readonly launchId: string }
  | { readonly kind: 'docs'; readonly view?: DocsView }
  | Page<'retired_profile' | 'not_found', { readonly pathname: string }>;

export type BotRoute = Extract<AppRoute, { kind: 'bots' | 'bot_new' | 'bot' }>;

export function isBotRoute(route: AppRoute): route is BotRoute {
  return route.kind === 'bots' || route.kind === 'bot_new' || route.kind === 'bot';
}

const details = (page: AnyRoute) =>
  page.options.staticData as AnyRoute['options']['staticData'] & {};

/** `route.path` loses its first slash once a router has the route. */
const declaredPath = ({ options }: AnyRoute) => (options as { readonly path: string }).path;

export function pageTitle(kind: AppRoute['kind']): string {
  return details(pages.find((page) => details(page).kind === kind) ?? root).title;
}

/** The address of a page. Of several, it is the one with all the fields the route has. */
export function routePath(route: AppRoute): string {
  if ('pathname' in route) return route.pathname;
  const { kind, ...given } = route;
  const fields: Readonly<Record<string, unknown>> = given;
  const names = Object.keys(fields).filter((name) => fields[name] !== undefined);
  const page = pages.find((candidate) => {
    const { kind: candidateKind, fields: fixed = {} } = details(candidate);
    const params = [...declaredPath(candidate).matchAll(/\$(\w+)/g)].map(([, name]) => name);
    const own = [...params, ...Object.keys(fixed)];
    return (
      candidateKind === kind &&
      own.length === names.length &&
      names.every((name) => own.includes(name) && (fixed[name] ?? fields[name]) === fields[name])
    );
  });
  if (!page) throw new Error('The route has no address.');
  return declaredPath(page).replace(/\$(\w+)/g, (_, name: string) =>
    encodeURIComponent(String(fields[name])),
  );
}

export interface NavigateOptions {
  readonly replace?: boolean;
  /** What the page opens with. */
  readonly search?: SearchPatch;
  /** Open the page of an earlier visit with the search it was left with. */
  readonly restore?: boolean;
  /** Runs once the address has changed, before the page does. */
  readonly onCommit?: () => void;
}

export interface AppRouter {
  readonly route: AppRoute;
  readonly backgroundRoute?: AppRoute;
  readonly usageAppearanceNotice?: boolean;
  readonly billingReturn?: boolean;
  readonly closeUsage?: () => void;
  readonly navigate: (route: AppRoute, options?: NavigateOptions) => void;
}
