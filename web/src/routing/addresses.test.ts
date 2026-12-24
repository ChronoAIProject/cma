import { expect, expectTypeOf, it } from 'vitest';
import { currentPath } from './oldAddresses';
import { parseRoute, router } from './router';
import { routePath, type AppRoute } from './routes';

const documentId = `doc_${'0a'.repeat(16)}`;

/** Written out by hand: an address, its route, and its link where that differs. */
const ADDRESSES: readonly (readonly [address: string, route: AppRoute, link?: string])[] = [
  ['/', { kind: 'home' }],
  ['', { kind: 'home' }, '/'],
  ['/agent-manager', { kind: 'agent_manager' }],
  ['/agent-manager/share/shr_1', { kind: 'agent_share', shareId: 'shr_1' }],
  ['/agents', { kind: 'inventory' }],
  ['/shared/agents', { kind: 'inventory', shared: true }],
  ['/organizations/org_1/agents', { kind: 'inventory', organization: 'org_1' }],
  ['/organizations/shared/agents', { kind: 'inventory', organization: 'shared' }],
  ['/agents/agt_1', { kind: 'agent', agentId: 'agt_1' }],
  ['/sandboxes/sbx_1', { kind: 'sandbox', sandboxId: 'sbx_1' }],
  ['/workspaces/wks_1', { kind: 'workspace', workspaceId: 'wks_1' }],
  ['/artifacts', { kind: 'artifacts' }],
  [`/artifacts/${documentId}`, { kind: 'document', documentId }],
  ['/event-gateway', { kind: 'event_gateway' }],
  ['/console', { kind: 'event_gateway' }, '/event-gateway'],
  ['/event-gateway/legacy-console', { kind: 'event_gateway' }, '/event-gateway'],
  ['/bots', { kind: 'bots' }],
  ['/bots/new', { kind: 'bot_new' }],
  ['/bots/new%20', { kind: 'bot', botId: 'new ' }],
  ['/bots/bot_1', { kind: 'bot', botId: 'bot_1' }],
  ['/triggers/manage', { kind: 'triggers' }],
  ['/triggers/manage/trg_1', { kind: 'trigger', triggerId: 'trg_1' }],
  ['/triggers/manage/trg_1/embed', { kind: 'trigger_embed', triggerId: 'trg_1' }],
  ['/triggers/manage/embed', { kind: 'trigger', triggerId: 'embed' }],
  ['/t/pub_1', { kind: 'public_trigger', publicId: 'pub_1' }],
  ['/t/pub_1/plc_1', { kind: 'public_trigger', publicId: 'pub_1', placementId: 'plc_1' }],
  ['/launches/lch_1', { kind: 'launch', launchId: 'lch_1' }],
  ['/operations', { kind: 'operations' }],
  ['/usage', { kind: 'usage' }],
  ['/settings', { kind: 'usage' }, '/usage'],
  ['/settings/general', { kind: 'usage' }, '/usage'],
  ['/settings/usage', { kind: 'usage' }, '/usage'],
  ['/account/deletion', { kind: 'account_deletion' }],
  ['/connection-return', { kind: 'connection_return' }],
  ['/docs', { kind: 'docs' }],
  ['/developer', { kind: 'docs' }, '/docs'],
  ['/docs/start-a-task', { kind: 'docs', view: 'start-a-task' }],
  ['/docs/environments-and-capacity', { kind: 'docs', view: 'environments-and-capacity' }],
  ['/docs/recover-and-continue', { kind: 'docs', view: 'recover-and-continue' }],
  ['/docs/find-your-outputs', { kind: 'docs', view: 'find-your-outputs' }],
  ['/docs/event-gateway', { kind: 'docs', view: 'event_gateway_protocol' }],

  // Identifiers are opaque: decoded once, never shortened, and encoded again in links.
  ['/agents/a%20b%3F%23', { kind: 'agent', agentId: 'a b?#' }],
  ['/agents/%252F', { kind: 'agent', agentId: '%2F' }],
  ['/agents/%E4%BB%BB%E5%8A%A1', { kind: 'agent', agentId: '任务' }],
  ['/agents/任务', { kind: 'agent', agentId: '任务' }, '/agents/%E4%BB%BB%E5%8A%A1'],
  ['/agents/a+b', { kind: 'agent', agentId: 'a+b' }, '/agents/a%2Bb'],
  ['/agents/...', { kind: 'agent', agentId: '...' }],
  ['/agents/:agentId', { kind: 'agent', agentId: ':agentId' }, '/agents/%3AagentId'],
  ['/organizations/a%20b/agents', { kind: 'inventory', organization: 'a b' }],
  ['/t/a%20b/c%20d', { kind: 'public_trigger', publicId: 'a b', placementId: 'c d' }],

  // Fixed parts of an address may be encoded too, except in the two console addresses.
  ['/%61gents', { kind: 'inventory' }, '/agents'],
  ['/bots/%6Eew', { kind: 'bot_new' }, '/bots/new'],
  ['/%64eveloper', { kind: 'docs' }, '/docs'],
  [
    '/docs/event%2Dgateway',
    { kind: 'docs', view: 'event_gateway_protocol' },
    '/docs/event-gateway',
  ],
  ['/%63onsole', { kind: 'not_found', pathname: '/%63onsole' }],
  [
    '/event-gateway/legacy%2Dconsole',
    { kind: 'not_found', pathname: '/event-gateway/legacy%2Dconsole' },
  ],

  // A slash at the end changes nothing.
  ['/agents/', { kind: 'inventory' }, '/agents'],
  ['/agents//', { kind: 'inventory' }, '/agents'],
  ['/agents/agt_1/', { kind: 'agent', agentId: 'agt_1' }, '/agents/agt_1'],
  ['/profiles/', { kind: 'retired_profile', pathname: '/profiles/' }],

  // Retired pages keep the address they were opened with.
  ...[
    '/profiles',
    '/profiles/event-workers',
    '/profiles/event-workers/ewp_1',
    '/profiles/agent-profiles/agp_1',
    '/profiles/workspace-profiles/wkp_1',
    '/profiles/sandbox-profiles/new',
    '/profiles/sandbox-profiles/a%20b',
    '/marketplace',
    '/marketplace/agent/agp_1',
    '/marketplace/workspace/wkp_1',
    '/marketplace/sandbox/sbp_1',
  ].map((pathname) => [pathname, { kind: 'retired_profile', pathname }] as const),

  ...[
    // Malformed
    'agents',
    'agents/agt_1',
    '//',
    '//agents',
    '//outside.example',
    '/agents//agt_1',
    '/console/',
    '/agents/.',
    '/agents/..',
    '/agents/../docs',
    '/agents/%2e%2e',
    '/agents/%2F',
    '/agents/a%2Fb',
    '/agents/%',
    '/agents/%C0%AF',
    '/%2Fagents',
    // Not a page
    '/unknown',
    '/Agents',
    '/agents ',
    '/agents?status=all',
    '/image-manager',
    '/index.html',
    '/agents/a/b',
    '/a/b/c/d/e',
    '/agent-manager/share',
    '/agent-manager/shr_1',
    '/shared',
    '/shared/other',
    '/organizations/org_1',
    '/organizations/org_1/other',
    '/console/unknown',
    '/event-gateway/unknown',
    '/bots/new/extra',
    '/triggers',
    '/triggers/trg_1',
    '/triggers/manage/trg_1/unknown',
    '/triggers/manage/trg_1/embed/extra',
    '/t',
    '/t/a/b/c',
    '/launches',
    '/operations/extra',
    '/usage/extra',
    '/settings/other',
    '/account',
    '/account/other',
    '/developer/extra',
    '/docs/event_gateway_protocol',
    '/docs/unknown',
    '/docs/start-a-task/extra',
    '/artifacts/doc_1',
    `/artifacts/${documentId}0`,
    `/artifacts/${documentId}%0A`,
    `/artifacts/${documentId.toUpperCase()}`,
    '/profiles/agp_1',
    '/profiles/agent/agp_1',
    '/profiles/unknown-profiles/agp_1',
    '/profiles/event-workers/ewp_1/extra',
    '/marketplace/agent',
    '/marketplace/agent-profiles/agp_1',
    '/marketplace/unknown/agp_1',
  ].map((pathname) => [pathname, { kind: 'not_found', pathname }] as const),
];

it.each(ADDRESSES.map(([address, route, link = address]) => ({ address, route, link })))(
  'reads $address',
  ({ address, route, link }) => {
    expect(parseRoute(address)).toEqual(route);
    expect(routePath(route)).toBe(link);
  },
);

it('keeps an identifier of any length', () => {
  const route: AppRoute = { kind: 'agent', agentId: 'x'.repeat(5000) };
  expect(parseRoute(`/agents/${route.agentId}`)).toEqual(route);
  expect(routePath(route)).toBe(`/agents/${route.agentId}`);
});

it('lists an address for every route', () => {
  const listed = new Set(
    ADDRESSES.map(([address]) => router.getMatchedRoutes(currentPath(address))[2]?.id),
  );
  expect(Object.keys(router.routesByPath).filter((id) => !listed.has(id))).toEqual([]);
});

it('links to a document without checking its identifier', () => {
  expect(routePath({ kind: 'document', documentId: 'doc 1' })).toBe('/artifacts/doc%201');
});

// Checked by `npm run typecheck`: an unused @ts-expect-error fails it.
it('refuses routes that are not declared', () => {
  const refused: readonly AppRoute[] = [
    // @ts-expect-error an unknown kind
    { kind: 'agnet' },
    // @ts-expect-error a missing parameter
    { kind: 'agent' },
    // @ts-expect-error a misspelt parameter
    { kind: 'agent', agentID: 'agt_1' },
    // @ts-expect-error a parameter of another page
    { kind: 'agent', agentId: 'agt_1', sandboxId: 'sbx_1' },
    // @ts-expect-error a page without parameters
    { kind: 'operations', id: 'x' },
    // @ts-expect-error the second parameter without the first
    { kind: 'public_trigger', placementId: 'plc_1' },
    // @ts-expect-error fields of two addresses
    { kind: 'inventory', shared: true, organization: 'org_1' },
    // @ts-expect-error a value the page does not accept
    { kind: 'docs', view: 'start-a-tsak' },
    // @ts-expect-error a retired page without its address
    { kind: 'retired_profile' },
  ];
  expect(refused).toHaveLength(9);
  expectTypeOf<Extract<AppRoute, { kind: 'agent' }>['agentId']>().toEqualTypeOf<string>();
});
