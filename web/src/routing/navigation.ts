import {
  readSearch,
  renewSearch,
  writeSearch,
  type AddressSearch,
  type SearchOf,
  type SearchPatch,
  type SearchRoute,
} from './addressSearch';
import {
  behindUsage,
  fields,
  history,
  listen as listenToBrowser,
  moving,
  refresh,
  routerAddress,
  settled,
  type Fields,
} from './history';
import { parseRoute, router } from './router';
import {
  newBotRoute,
  operationsRoute,
  routePath,
  sandboxRoute,
  usageRoute,
  type AppRoute,
  type NavigateOptions,
} from './routes';
import {
  withoutVisitState,
  writeVisitState,
  type VisitKind,
  type VisitOwner,
  type VisitStateOf,
} from './visitState';

/** A page with the address it has. A change of its search or state keeps the visit. */
export interface PageAddress extends AddressSearch {
  /** A new object for every visit, also when the address is the same. */
  readonly route: AppRoute;
  /** Tells two visits to one page apart. Undefined for a page that never had the address. */
  readonly visit?: number;
  readonly pathname: string;
  readonly state: Fields;
}

export interface Place {
  /** The page that shows, also behind Your usage. */
  readonly page: PageAddress;
  /** Your usage, while it is open. It has the address then. */
  readonly usage?: PageAddress;
}

const listeners = new Set<() => void>();
const arrivals = new Set<() => void>();
/** The address each visit was left with. */
const left = new WeakMap<AppRoute, PageAddress>();
const searchRoutes = [sandboxRoute, operationsRoute, usageRoute, newBotRoute];

let visits = 0;
let started = 0;
let place: Place | undefined;
let current: unknown;
let stopListening: (() => void) | undefined;
let awaited: { readonly visit: string; readonly onCommit: () => void } | undefined;

const front = ({ page, usage }: Place) => usage ?? page;
const href = ({ pathname, search, hash }: Omit<PageAddress, 'route' | 'visit' | 'state'>) =>
  pathname + search + hash;

function keep(
  at: Omit<PageAddress, 'route' | 'visit'>,
  same: PageAddress | undefined,
  behind = false,
): PageAddress {
  const route = same?.route ?? parseRoute(at.pathname);
  const next = { ...at, route, visit: same?.visit ?? (behind ? undefined : ++visits) };
  left.set(route, next);
  return next;
}

function locate(inPlace: boolean): Place {
  const { pathname, search, hash, state } = history.location;
  const shown = { pathname, search, hash, state: fields(state) };
  const { maskedLocation, ...behind } = router.latestLocation;
  if (!maskedLocation) return { page: keep(shown, inPlace ? place?.page : undefined) };
  const address = new URL(behind.publicHref, window.location.origin);
  const page = {
    pathname: address.pathname,
    search: address.search,
    hash: address.hash,
    state: fields(behind.state),
  };
  // The page behind Your usage is the one that was showing. It keeps its visit.
  const same = place && routePath(place.page.route) === page.pathname ? place.page : undefined;
  return { page: keep(page, same, true), usage: keep(shown, inPlace ? place?.usage : undefined) };
}

history.subscribe(({ action }) => {
  void router.load({ action });
  const { visit } = fields(history.location.state);
  const inPlace = action.type === 'REPLACE' && visit === current;
  current = visit;
  place = locate(inPlace);
  if (awaited?.visit === visit) awaited?.onCommit();
  if (!inPlace) {
    awaited = undefined;
    for (const listener of arrivals) listener();
  }
  for (const listener of listeners) listener();
});

/** Until something listens, the browser can move without telling the router. */
export function currentPlace(): Place {
  if (!stopListening) refresh();
  return (place ??= locate(false));
}

export const currentAddress = () => front(currentPlace());

/** The address the visit has, or had when it last showed. */
export const addressOf = (route: AppRoute) => left.get(route);

function listen(to: Set<() => void>, listener: () => void) {
  // The address of now is not an arrival to report.
  currentPlace();
  to.add(listener);
  stopListening ??= listenToBrowser();
  return () => {
    to.delete(listener);
    if (listeners.size + arrivals.size > 0) return;
    stopListening?.();
    stopListening = undefined;
  };
}

/** Reports every change of the address and of the state in its entry. */
export const subscribe = (listener: () => void) => listen(listeners, listener);

/** Reports each arrival at a page, before the page is told. A change in place is none. */
export const onArrival = (listener: () => void) => listen(arrivals, listener);

/** The application follows the address from now on, so links open without a page load. */
export function start() {
  started += 1;
  return () => {
    started -= 1;
  };
}

function go(address: string, { replace = false, onCommit }: NavigateOptions) {
  const from = currentPlace();
  if (moving()) return;
  const target = routerAddress(address).href;
  const toUsage = parseRoute(target.split(/[?#]/, 1)[0] ?? '').kind === 'usage';
  if (toUsage && from.usage && !replace) return;
  const { page } = from;
  const visit = crypto.randomUUID();
  const state = {
    ...(replace && withoutVisitState(front(from).state)),
    ...(toUsage &&
      behindUsage(href(page), from.usage ? page.state : { ...page.state, usage: true })),
    visit,
  };
  if (onCommit) awaited = { visit, onCommit };
  history[replace ? 'replace' : 'push'](target, state);
}

export function navigate(next: AppRoute, options: NavigateOptions = {}): void {
  const route = searchRoutes.find(({ options: { staticData } }) => staticData.kind === next.kind);
  const { search, hash } =
    options.search && route
      ? writeSearch(route, options.search)
      : { search: (options.restore && left.get(next)?.search) || '', hash: '' };
  go(routePath(next) + search + hash, options);
}

/** Opens an address of this site. Where the application does not run, the browser loads it. */
export function openAddress(address: string): void {
  if (started) go(address, {});
  else window.location.assign(address);
}

export function closeUsage(): void {
  if (currentPlace().page.state.usage && history.length > 1) history.back();
  else navigate({ kind: 'agent_manager' }, { replace: true });
}

/** Changes the entry of the visit in place. False while the browser refuses. */
function change(at: PageAddress, next: Partial<AddressSearch & Pick<PageAddress, 'state'>>) {
  const changed = { ...at, ...next };
  history.replace(href(changed), changed.state, { ignoreBlocker: true });
  return settled();
}

function replaceSearch(at: PageAddress, next: AddressSearch) {
  if (at.search === next.search && at.hash === next.hash) return;
  if (!change(at, next)) console.warn('The browser refused to update the address.');
}

/** The values to change, or how to find them from what the address has at that time. */
export type SearchChange<Route extends SearchRoute> =
  SearchPatch<Route> | ((values: SearchOf<Route>) => SearchPatch<Route>);

/**
 * Changes the search of a page in place, unless the page has lost the address. `ask` lets
 * unsaved work on the page object first.
 */
export function changeSearch<Route extends SearchRoute>(
  route: Route,
  patch: SearchChange<Route>,
  pathname: string,
  ask = false,
): void {
  const at = currentAddress();
  if (moving() || at.pathname !== pathname) return;
  const next = writeSearch(
    route,
    typeof patch === 'function' ? patch(readSearch(route, at)) : patch,
    at,
  );
  if (ask) history.replace(href({ ...at, ...next }), at.state);
  else replaceSearch(at, next);
}

/** Replaces the tab of an earlier release in the address of a page that shows. */
export function renewAddress(route: SearchRoute): void {
  const at = currentAddress();
  const renewed =
    !moving() && at.route.kind === route.options.staticData.kind && renewSearch(route, at);
  if (renewed) replaceSearch(at, renewed);
}

/** Keeps the state of a visit with its entry. False while the browser refuses. */
export function keepVisitState<Kind extends VisitKind>(
  kind: Kind,
  route: AppRoute,
  owner: VisitOwner,
  next: VisitStateOf<Kind>,
): boolean {
  const at = currentAddress();
  if (moving() || at.route !== route) return true;
  const state = writeVisitState(kind, at.state, at.pathname, owner, next);
  return !state || change(at, { state });
}
