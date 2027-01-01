import type { AppRoute } from './routes';
import { notificationCopy } from '../vocabulary/notificationCopy';

export const routeLabels = {
  home: 'CMA',
  agent_manager: 'Agent Manager',
  artifacts: 'Artifacts',
  notifications: 'Notifications',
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

export function routeTitle(route: AppRoute): string {
  if (route.kind === 'notifications') {
    const copy = notificationCopy();
    return route.notificationId ? copy.detail : copy.inbox;
  }
  return routeLabels[route.kind];
}

export function routeUnavailableTitle(route: AppRoute): string {
  if (route.kind === 'notifications') {
    const copy = notificationCopy();
    return route.notificationId ? copy.detailUnavailable : copy.inboxUnavailable;
  }
  return `${routeTitle(route)} unavailable`;
}

export function routeLoadingLabel(route: AppRoute): string {
  if (route.kind === 'notifications') return notificationCopy().loading;
  if (route.kind === 'docs') return 'Loading documentation';
  if (route.kind === 'artifacts' || route.kind === 'document') return 'Opening Artifacts';
  return `Loading ${routeLabels[route.kind]}`;
}
