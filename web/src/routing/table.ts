export type Path = `/${string}`;

export interface Address {
  /** `:name` stands for one segment and becomes a field of the route. */
  readonly path: Path;
  /** Fields the route carries besides the parameters in its path. */
  readonly fixed?: Readonly<Record<string, string | boolean>>;
  /** Values a parameter may take. Any other value is not this page. */
  readonly accept?: Readonly<Record<string, RegExp | readonly string[]>>;
}

export interface Page {
  readonly title: string;
  /** Links use the address whose fields the route has. */
  readonly paths: readonly (Path | Address)[];
  /** Other addresses that open the page without fields. Links never use them. */
  readonly aliases?: readonly Path[];
  /** Aliases compared before percent-decoding: `/%63onsole` is not `/console`. */
  readonly verbatimAliases?: readonly Path[];
  /** The route carries the address it was opened with instead of parameters. */
  readonly keepsAddress?: true;
}

/**
 * Every page, declared once. The route type, the parser, links and page titles
 * derive from this table in `routes.ts`.
 *
 * The order does not matter. When an address fits two paths, the path with fewer
 * parameters wins: `/bots/new` is not a Consumer named "new". Two paths that
 * overlap with equally many parameters fail `table.test.ts`.
 */
export const table = {
  home: { title: 'CMA', paths: ['/'] },
  agent_manager: { title: 'Agent Manager', paths: ['/agent-manager'] },
  agent_share: { title: 'Shared Agent', paths: ['/agent-manager/share/:shareId'] },
  inventory: {
    title: 'Agents',
    paths: [
      '/agents',
      { path: '/shared/agents', fixed: { shared: true } },
      '/organizations/:organization/agents',
    ],
  },
  agent: { title: 'Agent', paths: ['/agents/:agentId'] },
  sandbox: { title: 'Sandbox', paths: ['/sandboxes/:sandboxId'] },
  workspace: { title: 'Workspace', paths: ['/workspaces/:workspaceId'] },
  artifacts: { title: 'Artifacts', paths: ['/artifacts'] },
  document: {
    title: 'Artifact',
    paths: [{ path: '/artifacts/:documentId', accept: { documentId: /^doc_[a-f0-9]{32}$/ } }],
  },
  event_gateway: {
    title: 'Event Gateway',
    paths: ['/event-gateway'],
    // The documented compatibility entry redirects to /console. Accept both
    // when the Web app serves that destination.
    verbatimAliases: ['/console', '/event-gateway/legacy-console'],
  },
  bots: { title: 'Consumers', paths: ['/bots'] },
  bot: { title: 'Consumer', paths: ['/bots/:botId'] },
  bot_new: { title: 'New consumer', paths: ['/bots/new'] },
  triggers: { title: 'CMA Trigger', paths: ['/triggers/manage'] },
  trigger: { title: 'CMA Trigger', paths: ['/triggers/manage/:triggerId'] },
  trigger_embed: { title: 'CMA Trigger embed', paths: ['/triggers/manage/:triggerId/embed'] },
  public_trigger: { title: 'CMA Trigger', paths: ['/t/:publicId', '/t/:publicId/:placementId'] },
  launch: { title: 'Launch', paths: ['/launches/:launchId'] },
  operations: { title: 'Operations', paths: ['/operations'] },
  usage: {
    title: 'Your usage',
    paths: ['/usage'],
    aliases: ['/settings', '/settings/general', '/settings/usage'],
  },
  account_deletion: { title: 'Account deletion', paths: ['/account/deletion'] },
  docs: {
    title: 'Documentation',
    paths: [
      '/docs',
      {
        path: '/docs/:view',
        accept: {
          view: [
            'start-a-task',
            'environments-and-capacity',
            'recover-and-continue',
            'find-your-outputs',
          ],
        },
      },
      { path: '/docs/event-gateway', fixed: { view: 'event_gateway_protocol' } },
    ],
    // Retired: the SDK reader it named no longer exists.
    aliases: ['/developer'],
  },
  // Every address of the retired Profile and Marketplace pages opens one notice.
  // Sign-in returns to only some of them, so the route keeps the address.
  retired_profile: {
    title: 'Profiles',
    keepsAddress: true,
    paths: [
      '/profiles',
      '/profiles/event-workers',
      '/profiles/event-workers/:profileId',
      {
        path: '/profiles/:family/:profileId',
        accept: { family: ['agent-profiles', 'workspace-profiles', 'sandbox-profiles'] },
      },
      '/marketplace',
      {
        path: '/marketplace/:family/:profileId',
        accept: { family: ['agent', 'workspace', 'sandbox'] },
      },
    ],
  },
  not_found: { title: 'Page not found', keepsAddress: true, paths: [] },
} as const satisfies Readonly<Record<string, Page>>;
