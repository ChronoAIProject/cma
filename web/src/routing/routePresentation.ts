import type { AppRoute } from './routes';

export const routeLabels = {
  home: 'CMA',
  agent_manager: 'Agent Manager',
  artifacts: 'Artifacts',
  document: 'Artifact',
  event_gateway: 'Event Gateway',
  docs: 'Documentation',
  sandbox: 'Sandbox',
  workspace: 'Workspace',
  agent: 'Agent',
  agent_share: 'Shared Agent',
  inventory: 'Agents',
  bots: 'Consumers',
  bot_new: 'New consumer',
  bot: 'Consumer',
  profiles: 'Profiles',
  event_worker_profiles: 'Event Worker Profiles',
  event_worker_profile: 'Event Worker Profile',
  profile: 'Profile',
  marketplace: 'Profiles',
  marketplace_profile: 'Profile',
  triggers: 'CMA Trigger',
  trigger: 'CMA Trigger',
  trigger_embed: 'CMA Trigger embed',
  public_trigger: 'CMA Trigger',
  launch: 'Launch',
  operations: 'Operations',
  usage: 'Your usage',
  account_deletion: 'Account deletion',
  not_found: 'Page not found',
} satisfies Record<AppRoute['kind'], string>;

export function routeLoadingLabel(route: AppRoute): string {
  if (route.kind === 'docs') return 'Loading documentation';
  if (route.kind === 'artifacts' || route.kind === 'document') return 'Opening Artifacts';
  return `Loading ${routeLabels[route.kind]}`;
}
