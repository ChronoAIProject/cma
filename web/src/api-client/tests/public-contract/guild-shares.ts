import type { Dispatch } from './context.js';

export const guildShareDispatch: Record<string, Dispatch> = {
  'GET /api/v1/guild-shares': (c) => c.client.guildShares.list(c.options),
  'POST /api/v1/guild-shares': (c) => c.client.guildShares.create(c.body),
  'GET /api/v1/guild-shares/{id}': (c) => c.client.guildShares.read(c.param('id')),
  'POST /api/v1/guild-shares/{id}/cancel': (c) =>
    c.client.guildShares.cancel(c.param('id'), c.body),
  'POST /api/v1/guild-shares/{id}/restore': (c) =>
    c.client.guildShares.restore(c.param('id'), c.body),
  'POST /api/v1/guild-shares/{id}/replace-agent': (c) =>
    c.client.guildShares.replaceAgent(c.param('id'), c.body),
  'GET /api/v1/guild-shares/{id}/launch-grants': (c) =>
    c.client.guildShares.launchGrants(c.param('id'), c.options),
  'POST /api/v1/guild-shares/{id}/launch-grants': (c) =>
    c.client.guildShares.grantLaunch(c.param('id'), c.body, c.command),
  'POST /api/v1/guild-shares/{id}/launch-grants/{grant_id}/revoke': (c) =>
    c.client.guildShares.revokeLaunchGrant(c.param('id'), c.param('grant_id')),
  'GET /api/v1/guild-shares/{id}/launch-grants/{grant_id}/uses': (c) =>
    c.client.guildShares.launchUses(c.param('id'), c.param('grant_id'), c.options),
};
