import { act, fireEvent, render, screen } from '@testing-library/react';
import { useLayoutEffect } from 'react';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { useLibraryFilters } from '../documents/useLibraryFilters';
import { useOperationsTab, type OperationsTab } from '../operator/useOperationsTab';
import { useSandboxPageNavigation } from '../sandbox/useSandboxPageNavigation';
import { useUsageSelection } from '../usage/useUsageSelection';
import { resolveTabSelection } from '../ui/Tabs';
import { useUnsavedFormNavigation } from '../ui/forms/useUnsavedFormNavigation';
import { defaultSelection, type Selection } from '../usage/metrics/model';
import { RouterRoot } from './RouterRoot';
import type { AppRouter } from './routes';
import { useAppRouter } from './useRouter';

/*
 * The pages that keep state in the address or in the history entry, driven through
 * the router. Every expectation is written out by hand. The Agents list keeps its
 * own suite in ConsoleInventory.restore.test.tsx.
 */

type State = Readonly<Record<string, unknown>>;
type PageName = 'sandbox' | 'usage' | 'operations' | 'library';
let router: AppRouter;
interface Page {
  readonly state: State;
  readonly change: (next: never) => void;
}
let pages: Partial<Record<PageName, Page>> = {};
function useReport(name: PageName, page: Page) {
  useLayoutEffect(() => {
    pages[name] = page;
  });
}

const address = () => window.location.pathname + window.location.search + window.location.hash;
const state = (page: PageName) => pages[page]?.state;
const change = (page: PageName, next: unknown) => act(() => pages[page]?.change(next as never));

/** Only the filters that differ from an untouched report. */
const chosen = (selection: Selection): State =>
  Object.fromEntries(
    Object.entries(selection).filter(
      ([name, value]) => value !== defaultSelection[name as keyof Selection],
    ),
  );

function Sandbox() {
  const { tab, selectTab, viewProgress } = useSandboxPageNavigation('loading');
  useReport('sandbox', {
    state: { tab },
    change: (next: 'progress' | 'overview' | 'tools' | 'machine') =>
      next === 'progress' ? viewProgress() : selectTab(next),
  });
  return null;
}

function Usage({ viewer }: { readonly viewer: string }) {
  const [selection, select] = useUsageSelection(false, viewer);
  useReport('usage', {
    state: chosen(selection),
    change: (next: Partial<Selection>) => select({ ...selection, ...next }),
  });
  return null;
}

function Operations() {
  const [selected, selectTab, section, item] = useOperationsTab();
  const [selection, select] = useUsageSelection(true);
  const tabs = ['sandboxes', 'settings'];
  const tab = selected === 'activity' ? selected : resolveTabSelection(selected, tabs, tabs);
  useReport('operations', {
    state: { tab, ...(tab === 'settings' && { section, item }), ...chosen(selection) },
    change: (next: OperationsTab | Partial<Selection>) =>
      typeof next === 'string' ? selectTab(next) : select({ ...selection, ...next }),
  });
  return null;
}

function Library({ viewer }: { readonly viewer: string }) {
  const [{ scope, query }, replace] = useLibraryFilters(viewer);
  useReport('library', {
    state: { scope, query },
    change: (next: Partial<{ scope: 'all' | 'owned' | 'shared'; query: string }>) =>
      replace({ scope, query, ...next }),
  });
  return null;
}

function Editor() {
  return useUnsavedFormNavigation(true).navigationPrompt;
}

function Pages({ viewer = 'viewer-a', editing = false }) {
  const current = useAppRouter();
  useLayoutEffect(() => {
    router = current;
  });
  const page = current.backgroundRoute ?? current.route;
  return (
    <>
      {page.kind === 'sandbox' && <Sandbox key={page.sandboxId} />}
      {page.kind === 'operations' && <Operations />}
      {page.kind === 'artifacts' && <Library key={`library ${viewer}`} viewer={viewer} />}
      {current.route.kind === 'usage' && <Usage key={`usage ${viewer}`} viewer={viewer} />}
      {editing && <Editor />}
    </>
  );
}

const App = (props: { readonly viewer?: string; readonly editing?: boolean }) => (
  <RouterRoot>
    <Pages {...props} />
  </RouterRoot>
);

function open(at: string, historyState: unknown = null) {
  window.history.replaceState(historyState, '', at);
  return render(<App />);
}

function traverse(delta: number) {
  return act(async () => {
    const arrived = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    window.history.go(delta);
    await arrived;
  });
}

beforeEach(() => {
  pages = {};
  window.history.pushState(null, '', '/');
});
afterEach(() => sessionStorage.clear());

const sandbox = '/sandboxes/sbx_1';
const settings = '/operations?tab=settings';

function pageAt(at: string): PageName {
  if (at.startsWith('/sandboxes')) return 'sandbox';
  if (at.startsWith('/operations')) return 'operations';
  return at.startsWith('/artifacts') ? 'library' : 'usage';
}

/** The address opened, what the page reads from it, and the address left behind. */
const OPENED: readonly (readonly [at: string, read: State, left?: string])[] = [
  [sandbox, { tab: 'overview' }],
  [`${sandbox}?tab=overview`, { tab: 'overview' }],
  [`${sandbox}?tab=tools`, { tab: 'tools' }],
  [`${sandbox}?tab=machine`, { tab: 'machine' }],
  [`${sandbox}#progress`, { tab: 'overview' }],
  [`${sandbox}?tab=machine#workspaces`, { tab: 'machine' }],
  // Old tabs
  [`${sandbox}?tab=activity`, { tab: 'overview' }, `${sandbox}#progress`],
  [`${sandbox}?tab=access`, { tab: 'tools' }, `${sandbox}?tab=tools`],
  [`${sandbox}?tab=access#foreign`, { tab: 'tools' }, `${sandbox}?tab=tools`],
  [`${sandbox}?tab=workspaces`, { tab: 'machine' }, `${sandbox}?tab=machine#workspaces`],
  // Unknown values, parameters and fragments
  [`${sandbox}?tab=billing&other=1#foreign`, { tab: 'overview' }],
  [`${sandbox}?tab=`, { tab: 'overview' }],
  [`${sandbox}?tab=Tools`, { tab: 'overview' }],
  [`${sandbox}?tab=tools&tab=machine`, { tab: 'tools' }],
  [`${sandbox}#workspaces`, { tab: 'overview' }],
  [`${sandbox}?tab=tools#progress`, { tab: 'tools' }],

  ['/usage', {}],
  ['/usage?range=24h&order=desc', {}],
  ['/usage?range=7d&sandbox=sbx_1', { range: '7d', sandbox: 'sbx_1' }],
  [
    '/usage?sort=name&order=asc&status=paused&runtime=r&agent=agt_1&search=a%20b',
    { sort: 'name', order: 'asc', status: 'paused', runtime: 'r', agent: 'agt_1', search: 'a b' },
  ],
  [
    '/usage?range=custom&from=2026-01-01T00:00&to=2026-01-02T00:00',
    { range: 'custom', from: '2026-01-01T00:00', to: '2026-01-02T00:00' },
  ],
  ['/usage?range=9d&status=gone&sort=nothing&order=up', {}],
  ['/usage?owner=someone&sort=owner', {}],
  ['/usage?other=1&range=7d#foreign', { range: '7d' }],
  [`/usage?search=${'x'.repeat(300)}`, { search: 'x'.repeat(255) }],
  ['/usage?billing_return=1', {}],
  ['/settings?range=7d#foreign', { range: '7d' }, '/usage?range=7d#foreign'],
  ['/settings/general?range=7d', { range: '7d' }, '/usage?range=7d'],
  ['/settings/usage', {}, '/usage'],

  ['/operations', { tab: 'sandboxes' }],
  ['/operations?tab=sandboxes', { tab: 'sandboxes' }],
  ['/operations?tab=activity', { tab: 'activity' }],
  ['/operations?section=sandbox-limits&item=auto_pause', { tab: 'sandboxes' }],
  [
    '/operations?owner=o&sort=owner&range=30d',
    { tab: 'sandboxes', owner: 'o', sort: 'owner', range: '30d' },
  ],
  [settings, { tab: 'settings', section: 'warm-pools' }],
  [`${settings}&section=sandbox-limits`, { tab: 'settings', section: 'sandbox-limits' }],
  [
    `${settings}&section=sandbox-limits&item=auto_pause`,
    { tab: 'settings', section: 'sandbox-limits', item: 'auto_pause' },
  ],
  [`${settings}#setting-auto_pause`, { tab: 'settings', section: 'sandbox-limits' }],
  [
    `${settings}&section=feature-switches&item=marketplace#setting-auto_pause`,
    { tab: 'settings', section: 'sandbox-limits' },
  ],
  // Old tabs
  [
    '/operations?tab=usage&owner=o&range=7d',
    { tab: 'sandboxes', owner: 'o', range: '7d' },
    '/operations?owner=o&range=7d',
  ],
  [
    '/operations?tab=usage&section=sandbox-limits&item=auto_pause#setting-auto_pause',
    { tab: 'sandboxes' },
    '/operations',
  ],
  [
    '/operations?tab=warm_pools&other=1',
    { tab: 'settings', section: 'warm-pools' },
    `${settings}&other=1&section=warm-pools`,
  ],
  [
    '/operations?tab=warm_pools&section=sandbox-limits&item=auto_pause#setting-auto_pause',
    { tab: 'settings', section: 'warm-pools' },
    `${settings}&section=warm-pools`,
  ],
  [
    '/operations?tab=effective_config&owner=o',
    { tab: 'settings', section: 'service-configuration', owner: 'o' },
    `${settings}&owner=o&section=service-configuration`,
  ],
  // Unknown values, parameters and fragments
  ['/operations?tab=nothing', { tab: 'sandboxes' }],
  ['/operations?tab=', { tab: 'sandboxes' }],
  [
    `${settings}&section=nothing&item=nothing`,
    { tab: 'settings', section: 'service-configuration' },
  ],
  [`${settings}&section=`, { tab: 'settings', section: 'warm-pools' }],
  [
    `${settings}&section=sandbox-limits&item=cloud_metering`,
    { tab: 'settings', section: 'sandbox-limits' },
  ],
  [`${settings}&item=auto_pause`, { tab: 'settings', section: 'warm-pools' }],
  [`${settings}#setting-nothing`, { tab: 'settings', section: 'service-configuration' }],
  [`${settings}#foreign`, { tab: 'settings', section: 'warm-pools' }],

  ['/artifacts?query=plan#foreign', { scope: 'all', query: '' }],
];

it.each(OPENED.map(([at, read, left = at]) => ({ at, read, left })))(
  'opens $at',
  ({ at, read, left }) => {
    const entries = window.history.length;
    open(at);
    expect({ read: state(pageAt(at)), left: address() }).toEqual({ read, left });
    expect(window.history.length).toBe(entries);
  },
);

/** The address opened, the change made on the page, and the address it leaves. */
const CHANGED: readonly (readonly [at: string, next: unknown, read: State, left: string])[] = [
  [sandbox, 'tools', { tab: 'tools' }, `${sandbox}?tab=tools`],
  [`${sandbox}?tab=machine#workspaces`, 'overview', { tab: 'overview' }, sandbox],
  [`${sandbox}#progress`, 'tools', { tab: 'tools' }, `${sandbox}?tab=tools`],
  [`${sandbox}?tab=machine`, 'progress', { tab: 'overview' }, `${sandbox}#progress`],
  [`${sandbox}?tab=billing`, 'overview', { tab: 'overview' }, sandbox],
  [`${sandbox}?other=1#foreign`, 'tools', { tab: 'tools' }, `${sandbox}?other=1&tab=tools`],

  ['/usage', { range: '7d' }, { range: '7d' }, '/usage?range=7d'],
  ['/usage?range=7d', { range: '24h' }, {}, '/usage'],
  [
    '/usage?other=1&range=7d#foreign',
    { search: 'a b' },
    { range: '7d', search: 'a b' },
    '/usage?other=1&range=7d&search=a+b#foreign',
  ],
  ['/usage?range=9d&sort=owner', { sandbox: 's' }, { sandbox: 's' }, '/usage?sandbox=s'],

  ['/operations', 'activity', { tab: 'activity' }, '/operations?tab=activity'],
  ['/operations?tab=activity', 'sandboxes', { tab: 'sandboxes' }, '/operations'],
  [
    `${settings}&section=sandbox-limits&item=auto_pause&owner=o#foreign`,
    'activity',
    { tab: 'activity', owner: 'o' },
    '/operations?tab=activity&owner=o#foreign',
  ],
  [`${settings}#setting-auto_pause`, 'sandboxes', { tab: 'sandboxes' }, '/operations'],
  [
    `${settings}#setting-auto_pause`,
    'settings',
    { tab: 'settings', section: 'sandbox-limits' },
    `${settings}#setting-auto_pause`,
  ],
  [
    '/operations?owner=o&range=9d',
    { range: '7d' },
    { tab: 'sandboxes', owner: 'o', range: '7d' },
    '/operations?owner=o&range=7d',
  ],
  [
    '/artifacts?other=1#foreign',
    { query: 'plan' },
    { scope: 'all', query: 'plan' },
    '/artifacts?other=1#foreign',
  ],
];

it.each(CHANGED.map(([at, next, read, left]) => ({ at, next, read, left })))(
  'changes $next at $at',
  ({ at, next, read, left }) => {
    open(at, { unrelated: 'kept' });
    const entries = window.history.length;
    change(pageAt(at), next);
    expect({ read: state(pageAt(at)), left: address() }).toEqual({ read, left });
    expect(window.history.length).toBe(entries);
    expect(window.history.state.unrelated).toBe('kept');
  },
);

const library = (saved: object) => ({
  artifactLibrary: { viewer: 'viewer-a', scope: 'owned', query: 'plan', ...saved },
});
it.each([
  { saved: library({}), read: { scope: 'owned', query: 'plan' } },
  { saved: library({ viewer: 'viewer-b' }), read: { scope: 'all', query: '' } },
  { saved: library({ scope: 'mine' }), read: { scope: 'all', query: '' } },
  { saved: library({ query: 'x'.repeat(161) }), read: { scope: 'all', query: '' } },
  { saved: library({ query: undefined }), read: { scope: 'all', query: '' } },
  { saved: { artifactLibrary: 'plan' }, read: { scope: 'all', query: '' } },
])('reads the artifact filters $saved', ({ saved, read }) => {
  open('/artifacts', saved);
  expect(state('library')).toEqual(read);
  expect(window.history.state).toMatchObject(saved);
});

it('keeps the artifact filters out of the address and away from another account', () => {
  const view = open('/artifacts');
  change('library', { query: 'plan' });
  expect(address()).toBe('/artifacts');
  view.rerender(<App viewer="viewer-b" />);
  expect(state('library')).toEqual({ scope: 'all', query: '' });
  view.rerender(<App viewer="viewer-a" />);
  expect(state('library')).toEqual({ scope: 'all', query: 'plan' });
  view.rerender(<App viewer="viewer-b" />);
  change('library', { scope: 'shared' });
  view.rerender(<App viewer="viewer-a" />);
  expect(state('library')).toEqual({ scope: 'all', query: '' });
});

const KEPT: readonly (readonly [at: string, next: unknown, read: State, left: string])[] = [
  [sandbox, 'machine', { tab: 'machine' }, `${sandbox}?tab=machine`],
  ['/operations', 'activity', { tab: 'activity' }, '/operations?tab=activity'],
  ['/operations', { owner: 'o' }, { tab: 'sandboxes', owner: 'o' }, '/operations?owner=o'],
  ['/artifacts', { query: 'plan' }, { scope: 'all', query: 'plan' }, '/artifacts'],
];

it.each(KEPT.map(([at, next, read, left]) => ({ at, next, read, left })))(
  'returns to $next at $at with Back, Forward and a reload',
  async ({ at, next, read, left }) => {
    const page = pageAt(at);
    const view = open(at);
    change(page, next);
    act(() => router.navigate({ kind: 'docs' }));
    const entries = window.history.length;
    const expected = { read, left };
    delete pages[page];
    await traverse(-1);
    expect({ read: state(page), left: address() }).toEqual(expected);
    await traverse(1);
    expect(address()).toBe('/docs');
    delete pages[page];
    await traverse(-1);
    expect({ read: state(page), left: address() }).toEqual(expected);
    view.unmount();
    delete pages[page];
    render(<App />);
    expect({ read: state(page), left: address() }).toEqual(expected);
    expect(window.history.length).toBe(entries);
  },
);

it('returns to the filters of Your usage with Back, Forward and a reload', async () => {
  const view = open('/docs');
  act(() => router.navigate({ kind: 'usage' }));
  change('usage', { range: '7d' });
  const entries = window.history.length;
  await traverse(-1);
  expect(address()).toBe('/docs');
  await traverse(1);
  expect([state('usage'), address()]).toEqual([{ range: '7d' }, '/usage?range=7d']);
  view.unmount();
  pages = {};
  render(<App />);
  expect(state('usage')).toEqual({ range: '7d' });
  expect(router.backgroundRoute).toEqual({ kind: 'docs' });
  expect(window.history.length).toBe(entries);
  // A second visit starts from the defaults.
  await traverse(-1);
  act(() => router.navigate({ kind: 'usage' }));
  expect([state('usage'), address()]).toEqual([{}, '/usage']);
});

it.each([
  { at: '/operations', first: 'activity', next: 'settings', left: settings },
  { at: '/usage', first: { range: '7d' }, next: { search: 'a' }, left: '/usage?search=a' },
  { at: sandbox, first: 'tools', next: 'machine', left: `${sandbox}?tab=machine` },
])('keeps the later of two changes in one step at $at', ({ at, first, next, left }) => {
  open(at);
  const entries = window.history.length;
  const page = pages[pageAt(at)];
  act(() => {
    page?.change(first as never);
    page?.change(next as never);
  });
  expect(address()).toBe(left);
  expect(window.history.length).toBe(entries);
});

const button = (name: string) => screen.getByRole('button', { name });

it('asks before an Operations tab replaces unsaved work', async () => {
  const view = open(settings);
  view.rerender(<App editing />);
  change('operations', 'activity');
  expect([state('operations')?.tab, address()]).toEqual(['settings', settings]);
  fireEvent.click(button('Stay'));
  expect([state('operations')?.tab, address()]).toEqual(['settings', settings]);
  change('operations', 'activity');
  await act(async () => fireEvent.click(button('Leave without saving')));
  expect([state('operations')?.tab, address()]).toEqual(['activity', '/operations?tab=activity']);
});

it.each([
  { at: sandbox, next: 'tools', left: `${sandbox}?tab=tools` },
  { at: '/operations', next: { range: '7d' }, left: '/operations?range=7d' },
  { at: '/artifacts', next: { query: 'plan' }, left: '/artifacts' },
])('changes $next at $at without asking about unsaved work', ({ at, next, left }) => {
  const view = open(at);
  view.rerender(<App editing />);
  change(pageAt(at), next);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(address()).toBe(left);
});

it('shows neither the address nor the state of the entry Back asked for until leaving is confirmed', async () => {
  const view = open(settings);
  act(() => router.navigate({ kind: 'sandbox', sandboxId: 'sbx_1' }));
  change('sandbox', 'machine');
  view.rerender(<App editing />);
  const entry: unknown = window.history.state;
  window.history.back();
  await screen.findByRole('dialog');
  expect([address(), window.history.state]).toEqual([`${sandbox}?tab=machine`, entry]);
  expect(state('sandbox')).toEqual({ tab: 'machine' });
  fireEvent.click(button('Stay'));
  expect([address(), router.route.kind]).toEqual([`${sandbox}?tab=machine`, 'sandbox']);
  window.history.back();
  await screen.findByRole('dialog');
  await traverseOnLeave();
  expect([address(), state('operations')]).toEqual([
    settings,
    { tab: 'settings', section: 'warm-pools' },
  ]);
});

function traverseOnLeave() {
  return act(async () => {
    const arrived = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    fireEvent.click(button('Leave without saving'));
    await arrived;
  });
}

it('keeps the Sandbox tab and the artifact filters behind Your usage', async () => {
  open(`${sandbox}?tab=machine`);
  act(() => router.navigate({ kind: 'usage' }));
  change('usage', { sandbox: 'sbx_1' });
  expect(state('sandbox')).toEqual({ tab: 'machine' });
  await traverse(-1);
  expect([state('sandbox'), address()]).toEqual([{ tab: 'machine' }, `${sandbox}?tab=machine`]);

  act(() => router.navigate({ kind: 'artifacts' }));
  change('library', { query: 'plan' });
  act(() => router.navigate({ kind: 'usage' }));
  expect(state('library')).toEqual({ scope: 'all', query: 'plan' });
  await traverse(-1);
  expect(state('library')).toEqual({ scope: 'all', query: 'plan' });
});

it.each([
  { at: '/operations?owner=o&range=7d', read: { tab: 'sandboxes', owner: 'o', range: '7d' } },
  {
    at: `${settings}&section=sandbox-limits`,
    read: { tab: 'settings', section: 'sandbox-limits' },
  },
])('keeps $at behind Your usage, whose filters are its own', async ({ at, read }) => {
  const view = open(at);
  act(() => router.navigate({ kind: 'usage' }));
  change('usage', { range: '30d' });
  expect([state('operations'), state('usage')]).toEqual([read, { range: '30d' }]);
  change('operations', 'activity');
  expect([state('operations'), address()]).toEqual([read, '/usage?range=30d']);
  view.unmount();
  pages = {};
  render(<App />);
  expect([state('operations'), state('usage')]).toEqual([read, { range: '30d' }]);
  await traverse(-1);
  expect([state('operations'), address()]).toEqual([read, at]);
});
