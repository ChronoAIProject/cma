import { browserHistory } from './browserHistory';
import { requestNavigation } from './navigationGuard';
import {
  matchRoute,
  parseRoute,
  readSearch,
  renewSearch,
  routePath,
  writeSearch,
  type AddressSearch,
  type AppRoute,
  type NavigateOptions,
  type SearchKind,
  type SearchOf,
  type SearchPatch,
} from './routes';
import type { Path } from './table';
import {
  visitStateBehind,
  writeVisitState,
  type VisitKind,
  type VisitOwner,
  type VisitStateOf,
} from './visitState';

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
const arrivals = new Set<() => void>();
/** The number of each visit, and the search it was left with. */
const visits = new WeakMap<AppRoute, { readonly number: number; readonly search: string }>();
let visitCount = 0;
let started = 0;
let history: ReturnType<typeof browserHistory> | undefined;
let current: RouterLocation | undefined;
/** What the browser had after the router last read or wrote it. */
let seen: { readonly address: string; readonly state: unknown } | undefined;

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

const browserAddress = () =>
  window.location.pathname + window.location.search + window.location.hash;

/** Changes the entry in place. Safari refuses a burst of changes; the router then keeps its own. */
function write(url: string, state: unknown): boolean {
  let accepted = true;
  try {
    window.history.replaceState(state, '', url);
  } catch {
    accepted = false;
  }
  seen = { address: browserAddress(), state: window.history.state };
  history?.sync();
  return accepted;
}

function keep(next: RouterLocation): RouterLocation {
  current = next;
  const { route } = next.visit;
  visits.set(route, { number: visits.get(route)?.number ?? ++visitCount, search: next.search });
  return next;
}

function arrive(): RouterLocation {
  const { pathname: opened, search, hash } = window.location;
  const { route, alias } = matchRoute(opened);
  const pathname = alias ? routePath(route) : opened;
  // Back never repeats the redirect.
  if (alias) write(pathname + search + hash, window.history.state);
  const state: unknown = window.history.state;
  seen = { address: browserAddress(), state };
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
  const { pathname, search, hash } = window.location;
  const address = pathname + search + hash;
  const state: unknown = window.history.state;
  if (current && seen?.address === address && seen.state === state) return current;
  if (!current || !history || current.pathname !== pathname) return arrive();
  seen = { address, state };
  return keep({ ...current, search, hash, state });
}

/** Until something listens, the browser can move without telling the router. */
const location = () => (history && current ? current : observe());

function emit() {
  for (const listener of listeners) listener();
}

function publish() {
  const previous = location().visit;
  const next = arrive();
  const { background } = next.visit;
  // The page behind Your usage is the one that was showing. It keeps its visit.
  if (background && routePath(background.route) === routePath(previous.route))
    keep({
      ...next,
      visit: { ...next.visit, background: { ...background, route: previous.route } },
    });
  for (const listener of arrivals) listener();
  emit();
}

function attach() {
  if (!history) {
    observe();
    history = browserHistory(publish);
  }
  return history;
}

function listen(to: Set<() => void>, listener: () => void) {
  to.add(listener);
  attach();
  return () => {
    to.delete(listener);
    if (listeners.size + arrivals.size > 0) return;
    history?.dispose();
    history = undefined;
  };
}

/** Reports every change of the address and of the state in its entry. */
const subscribe = (listener: () => void) => listen(listeners, listener);

/** Reports each arrival at a page, before the page is told. A change in place is none. */
const onArrival = (listener: () => void) => listen(arrivals, listener);

/** The application follows the address from now on, so links open without a page load. */
function start() {
  started += 1;
  attach().mark();
  observe();
  return () => {
    started -= 1;
  };
}

function go(next: AppRoute, address: string, { replace, onCommit }: NavigateOptions) {
  const opened = attach();
  // The address read now would be that of an entry the reader only passes.
  if (opened.traversing()) return;
  const from = observe();
  const fromUsage = from.visit.route.kind === 'usage';
  if (fromUsage && next.kind === 'usage' && !replace) return;
  const opening = next.kind === 'usage' && !fromUsage;
  const state = opening
    ? {
        usageBackground: from.pathname + from.search + from.hash,
        ...visitStateBehind(from.visit.route.kind, from.state),
      }
    : next.kind === 'usage'
      ? from.state
      : null;
  opened.navigate(address, state, replace, onCommit);
}

function navigate(next: AppRoute, options: NavigateOptions = {}) {
  const { search, hash } = options.search
    ? writeSearch(next.kind, options.search)
    : { search: (options.restore && visits.get(next)?.search) || '', hash: '' };
  go(next, routePath(next) + search + hash, options);
}

/** Opens an address of this site. Where the application does not run, the browser loads it. */
function open(address: string) {
  if (!started) window.location.assign(address);
  else go(parseRoute(new URL(address, window.location.origin).pathname), address, {});
}

function closeUsage() {
  if (savedBackground(location().state) && window.history.length > 1) window.history.back();
  else navigate(agentManager, { replace: true });
}

/** Changes the entry of the visit in place. False when the browser refuses. */
function change(at: RouterLocation, next: Partial<AddressSearch & Pick<RouterLocation, 'state'>>) {
  const changed = { ...at, ...next };
  const accepted = write(changed.pathname + changed.search + changed.hash, changed.state);
  keep({ ...changed, state: accepted ? window.history.state : changed.state });
  emit();
  return accepted;
}

function replaceSearch(at: RouterLocation, { search, hash }: AddressSearch) {
  if (at.search === search && at.hash === hash) return true;
  const accepted = change(at, { search, hash });
  if (!accepted) console.warn('The browser refused to update the address.');
  return accepted;
}

/** The values to change, or how to find them from what the address has at that time. */
export type SearchChange<K extends SearchKind> =
  SearchPatch<K> | ((values: SearchOf<K>) => SearchPatch<K>);

/**
 * Changes the search of a page in place. False when the browser refuses, or when the page has
 * lost the address. `ask` lets unsaved work on the page object first.
 */
function setSearch<K extends SearchKind>(
  kind: K,
  patch: SearchChange<K>,
  pathname: string,
  ask = false,
): boolean {
  if (history?.traversing()) return false;
  const at = observe();
  if (at.pathname !== pathname) return false;
  const changed = typeof patch === 'function' ? patch(readSearch(kind, at)) : patch;
  const next = writeSearch(kind, changed, at);
  if (!ask) return replaceSearch(at, next);
  let accepted = false;
  requestNavigation({ url: pathname + next.search + next.hash, state: at.state }, () => {
    accepted = setSearch(kind, patch, pathname);
  });
  return accepted;
}

/**
 * Takes a token out of the address. Where the browser refuses, the router does not act as if
 * the token were gone: the caller has to know, and can try again.
 */
function removeHash(): boolean {
  if (history?.traversing()) return false;
  const at = observe();
  if (!write(at.pathname + at.search, at.state)) return false;
  keep({ ...at, hash: '', state: window.history.state });
  emit();
  return true;
}

/** Replaces the old values in the address of a page that shows. */
function renewAddress(kind: SearchKind) {
  if (history?.traversing()) return;
  const at = observe();
  const renewed = at.visit.route.kind === kind && renewSearch(kind, at);
  if (renewed) replaceSearch(at, renewed);
}

/** Keeps the state of a visit with its entry. False when the browser refuses. */
function setVisitState<K extends VisitKind>(
  kind: K,
  route: AppRoute,
  owner: VisitOwner,
  next: VisitStateOf<K>,
): boolean {
  if (history?.traversing()) return true;
  const at = observe();
  const state =
    at.visit.route === route &&
    at.pathname === routePath(route) &&
    writeVisitState(kind, at.state, at.pathname, owner, next);
  return !state || change(at, { state });
}

/** The one owner of the address, the browser history and the state in its entries. */
export const router = {
  location,
  visit: () => location().visit,
  /** Tells two visits to one page apart. Undefined for a page that never had the address. */
  visitNumber: (route: AppRoute) => visits.get(route)?.number,
  subscribe,
  onArrival,
  start,
  navigate,
  open,
  closeUsage,
  setSearch,
  removeHash,
  renewAddress,
  setVisitState,
};
