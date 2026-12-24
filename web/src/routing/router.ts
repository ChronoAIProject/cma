import { browserHistory } from './browserHistory';
import { inventoryEntry, recordInventoryArrival, retireInventoryArrival } from './inventoryVisit';
import {
  matchRoute,
  parseRoute,
  renewSearch,
  routePath,
  writeSearch,
  type AddressSearch,
  type AppRoute,
  type NavigateOptions,
  type SearchKind,
  type SearchPatch,
} from './routes';
import type { Path } from './table';

/** One arrival at a page. A change of its search or state keeps the visit. */
export interface Visit {
  /** A new object for every visit, also when the address is the same. */
  readonly route: AppRoute;
  /** The page behind Your usage, which has the address itself. */
  readonly background?: { readonly route: AppRoute; readonly pathname: string } & AddressSearch;
  /** The other address the page was opened with. The router has replaced it. */
  readonly alias?: Path;
  readonly billingReturn: boolean;
}

export interface RouterLocation extends AddressSearch {
  readonly visit: Visit;
  readonly pathname: string;
  readonly state: unknown;
}

const agentManager: AppRoute = { kind: 'agent_manager' };
const agentManagerBackground = {
  route: agentManager,
  pathname: routePath(agentManager),
  search: '',
  hash: '',
};

const listeners = new Set<() => void>();
/** The search each visit was left with. */
const searches = new WeakMap<AppRoute, string>();
let history: ReturnType<typeof browserHistory> | undefined;
let current: RouterLocation | undefined;
/** What the browser had after the router last read or wrote it. */
let seen: { readonly href: string; readonly state: unknown } | undefined;

function savedBackground(state: unknown): Visit['background'] {
  const value: unknown =
    state && typeof state === 'object' && 'usageBackground' in state
      ? state.usageBackground
      : undefined;
  if (typeof value !== 'string' || !value.startsWith('/') || value.startsWith('//')) return;
  const { pathname, search, hash } = new URL(value, window.location.origin);
  const route = parseRoute(pathname);
  if (route.kind !== 'usage' && route.kind !== 'not_found')
    return { route, pathname, search, hash };
}

/** Changes the entry in place. Safari refuses a burst of changes; the router then keeps its own. */
function write(url: string, state: unknown): boolean {
  let accepted = true;
  try {
    window.history.replaceState(state, '', url);
  } catch {
    accepted = false;
  }
  seen = { href: window.location.href, state: window.history.state };
  return accepted;
}

function keep(next: RouterLocation): RouterLocation {
  current = next;
  searches.set(next.visit.route, next.search);
  return next;
}

function arrive(): RouterLocation {
  const { pathname: opened, search, hash } = window.location;
  const { route, alias } = matchRoute(opened);
  const pathname = alias ? routePath(route) : opened;
  if (route.kind === 'inventory') recordInventoryArrival(route, pathname);
  // Back never repeats the redirect.
  if (alias) write(pathname + search + hash, window.history.state);
  const state: unknown = window.history.state;
  seen = { href: window.location.href, state };
  return keep({
    visit: {
      route,
      alias,
      billingReturn: opened === '/usage' && search === '?billing_return=1' && !hash,
      background:
        route.kind === 'usage' ? (savedBackground(state) ?? agentManagerBackground) : undefined,
    },
    pathname,
    search,
    hash,
    state,
  });
}

/** Reads the browser again, unless nothing but the router has changed it. */
function observe(): RouterLocation {
  const { href, pathname, search, hash } = window.location;
  const state: unknown = window.history.state;
  if (current && seen?.href === href && seen.state === state) return current;
  if (!current || !history || current.pathname !== pathname) return arrive();
  seen = { href, state };
  return keep({ ...current, search, hash, state });
}

/** Until something listens, the browser can move without telling the router. */
const location = () => (history && current ? current : observe());

function emit() {
  for (const listener of listeners) listener();
}

function publish() {
  const previous = location().visit;
  retireInventoryArrival(previous.route);
  const next = arrive();
  const { background } = next.visit;
  // The page behind Your usage is the one that was showing. It keeps its visit.
  if (background && routePath(background.route) === routePath(previous.route))
    keep({
      ...next,
      visit: { ...next.visit, background: { ...background, route: previous.route } },
    });
  emit();
}

function attach() {
  if (!history) {
    observe();
    history = browserHistory(publish);
  }
  return history;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  attach();
  return () => {
    listeners.delete(listener);
    if (listeners.size > 0) return;
    history?.dispose();
    history = undefined;
  };
}

/** Marks the entry the application opened on. Its place in the history identifies a visit. */
function start() {
  const at = location();
  const unmarked =
    at.visit.route.kind === 'inventory' &&
    routePath(at.visit.route) === at.pathname &&
    !inventoryEntry(at.pathname);
  attach().mark();
  observe();
  if (unmarked) publish();
}

function navigate(next: AppRoute, options: NavigateOptions = {}) {
  const opened = attach();
  // The address read now would be that of an entry the reader only passes.
  if (opened.traversing()) return;
  const from = observe();
  const fromUsage = from.visit.route.kind === 'usage';
  if (fromUsage && next.kind === 'usage' && !options.replace) return;
  const opening = next.kind === 'usage' && !fromUsage;
  const state = opening
    ? {
        usageBackground: from.pathname + from.search + from.hash,
        ...(from.visit.route.kind === 'artifacts' && {
          artifactLibrary: (window.history.state as { artifactLibrary?: unknown } | null)
            ?.artifactLibrary,
        }),
      }
    : next.kind === 'usage'
      ? from.state
      : null;
  const { search, hash } = options.search
    ? writeSearch(next.kind, options.search)
    : { search: (options.restore && searches.get(next)) || '', hash: '' };
  opened.navigate(
    routePath(next) + search + hash,
    state,
    options.replace,
    options.onCommit,
    next.kind === 'inventory' || from.visit.route.kind === 'inventory',
  );
}

function closeUsage() {
  if (savedBackground(location().state) && window.history.length > 1) window.history.back();
  else navigate(agentManager, { replace: true });
}

function replaceSearch({ search, hash }: AddressSearch) {
  const at = location();
  if (at.search === search && at.hash === hash) return;
  if (!write(at.pathname + search + hash, at.state))
    console.warn('The browser refused to update the address.');
  keep({ ...at, search, hash });
  emit();
}

/** Changes the search of a page in place. A page that has lost the address changes nothing. */
function setSearch(kind: SearchKind, patch: SearchPatch, pathname: string) {
  if (history?.traversing()) return;
  const at = observe();
  if (at.pathname === pathname) replaceSearch(writeSearch(kind, patch, at));
}

/** Replaces the old values in the address of a page that shows. */
function renewAddress(kind: SearchKind) {
  if (history?.traversing()) return;
  const at = observe();
  const renewed = at.visit.route.kind === kind && renewSearch(kind, at);
  if (renewed) replaceSearch(renewed);
}

/** The one owner of the address, the browser history and the state in its entries. */
export const router = {
  location,
  visit: () => location().visit,
  subscribe,
  start,
  navigate,
  closeUsage,
  setSearch,
  renewAddress,
};
