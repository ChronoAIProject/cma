import { inventoryStatuses } from './inventoryStatus';
import { readCursors } from './inventoryVisit';
import { choice, text, type Param } from './search';
import { storedChoice, storedText, type Stored } from './stored';
import { accountUsageFilters, operationsUsageFilters } from './usageFilters';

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
  /**
   * What the page keeps in its address behind the path. `hash` is the fragment, any
   * other name a query parameter. The router leaves parameters it does not find here.
   */
  readonly search?: Readonly<Record<string, Param<string>>>;
  /**
   * Values in links of earlier releases, by parameter, and what they mean now. The
   * address changes once the page shows, because sign-in cannot return to a fragment.
   */
  readonly oldSearch?: Readonly<
    Record<string, Readonly<Record<string, Readonly<Record<string, string>>>>>
  >;
  /**
   * What the page keeps with its history entry. Back and a reload find it again, for the
   * account that left it, and it never appears in an address that can be shared.
   */
  readonly visit?: {
    readonly key: string;
    readonly state: Readonly<Record<string, Stored<unknown>>>;
    /** The record also names its page and the sign-in in which the account was verified. */
    readonly verified?: true;
    /** The page shows its state behind Your usage, also after a reload. */
    readonly behindUsage?: true;
  };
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
  agent_share: {
    title: 'Shared Agent',
    paths: ['/agent-manager/share/:shareId'],
    // The share token. The page takes it out of the address at once.
    search: { hash: text() },
  },
  inventory: {
    title: 'Agents',
    paths: [
      '/agents',
      { path: '/shared/agents', fixed: { shared: true } },
      '/organizations/:organization/agents',
    ],
    visit: {
      key: 'inventoryVisit',
      verified: true,
      state: {
        status: storedChoice('all', ...inventoryStatuses),
        origin: storedText(),
        channel: storedText(),
        cursors: readCursors,
      },
    },
  },
  agent: { title: 'Agent', paths: ['/agents/:agentId'] },
  sandbox: {
    title: 'Sandbox',
    paths: ['/sandboxes/:sandboxId'],
    search: {
      tab: choice('overview', 'tools', 'machine'),
      hash: choice('', 'progress', 'workspaces'),
    },
    oldSearch: {
      tab: {
        activity: { tab: 'overview', hash: 'progress' },
        access: { tab: 'tools', hash: '' },
        workspaces: { tab: 'machine', hash: 'workspaces' },
      },
    },
  },
  workspace: { title: 'Workspace', paths: ['/workspaces/:workspaceId'] },
  artifacts: {
    title: 'Artifacts',
    paths: ['/artifacts'],
    visit: {
      key: 'artifactLibrary',
      behindUsage: true,
      state: { scope: storedChoice('all', 'owned', 'shared'), query: storedText(160) },
    },
  },
  document: {
    title: 'Artifact',
    paths: [{ path: '/artifacts/:documentId', accept: { documentId: /^doc_[a-f0-9]{32}$/ } }],
    // `token=` and the share token. The page takes it out of the address at once.
    search: { hash: text() },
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
  bot_new: {
    title: 'New consumer',
    paths: ['/bots/new'],
    // The draft of a setup link. The form takes it out of the address.
    search: { setup: text() },
  },
  triggers: { title: 'CMA Trigger', paths: ['/triggers/manage'] },
  trigger: { title: 'CMA Trigger', paths: ['/triggers/manage/:triggerId'] },
  trigger_embed: { title: 'CMA Trigger embed', paths: ['/triggers/manage/:triggerId/embed'] },
  public_trigger: { title: 'CMA Trigger', paths: ['/t/:publicId', '/t/:publicId/:placementId'] },
  launch: { title: 'Launch', paths: ['/launches/:launchId'] },
  operations: {
    title: 'Operations',
    paths: ['/operations'],
    search: {
      tab: choice('sandboxes', 'settings', 'activity'),
      // Platform settings know their sections, items and `setting-` anchors.
      section: text(),
      item: text(),
      hash: text(),
      ...operationsUsageFilters,
    },
    oldSearch: {
      tab: {
        usage: { tab: 'sandboxes', section: '', item: '', hash: '' },
        warm_pools: { tab: 'settings', section: 'warm-pools', item: '', hash: '' },
        effective_config: {
          tab: 'settings',
          section: 'service-configuration',
          item: '',
          hash: '',
        },
      },
    },
  },
  usage: {
    title: 'Your usage',
    paths: ['/usage'],
    aliases: ['/settings', '/settings/general', '/settings/usage'],
    search: accountUsageFilters,
  },
  account_deletion: { title: 'Account deletion', paths: ['/account/deletion'] },
  connection_return: { title: 'Returning to CMA', paths: ['/connection-return'] },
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
