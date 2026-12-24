import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from 'react';
import { readSearch, type SearchOf, type SearchRoute } from './addressSearch';
import {
  changeSearch,
  closeUsage,
  currentPlace,
  keepVisitState,
  navigate,
  renewAddress,
  start,
  subscribe,
  type PageAddress,
  type SearchChange,
} from './navigation';
import { openedPath } from './history';
import type { AppRoute, AppRouter } from './routes';
import { readVisitState, type VisitKind, type VisitOwner, type VisitStateOf } from './visitState';

interface FollowedPage extends Omit<PageAddress, 'route' | 'visit'> {
  /** The page shows and has the address itself. */
  readonly shown: boolean;
  readonly route?: AppRoute;
}

const nowhere: FollowedPage = { shown: false, pathname: '', search: '', hash: '', state: {} };

/** Follows the address of a page, and stays with the last one while another page has it. */
function followPage(kind: AppRoute['kind']) {
  let followed = nowhere;
  return () => {
    const { page, usage } = currentPlace();
    const at = [usage, page].find((shown) => shown?.route.kind === kind);
    const next: FollowedPage = {
      ...(at ?? followed),
      shown: at !== undefined && at === (usage ?? page),
    };
    if ((Object.keys(next) as (keyof FollowedPage)[]).some((name) => next[name] !== followed[name]))
      followed = next;
    return followed;
  };
}

/** The address of a page as `usePageSearch` reads it, for links that keep the rest of it. */
export function usePageAddress(kind: AppRoute['kind']): FollowedPage {
  const [read] = useState(() => followPage(kind));
  return useSyncExternalStore(subscribe, read);
}

/**
 * What a page keeps in its address. A page behind another one, or in a hidden portal,
 * has the values it was left with and cannot change the address of the page that shows.
 */
export function usePageSearch<Route extends SearchRoute>(
  route: Route,
): readonly [
  SearchOf<Route>,
  (patch: SearchChange<Route>, options?: { readonly ask: boolean }) => void,
] {
  const { shown, pathname, search, hash } = usePageAddress(route.options.staticData.kind);
  const values = useMemo(() => readSearch(route, { search, hash }), [route, search, hash]);
  useEffect(() => {
    if (shown) renewAddress(route);
  }, [route, shown, search]);
  const setSearch = useCallback(
    (patch: SearchChange<Route>, options?: { readonly ask: boolean }) =>
      changeSearch(route, patch, pathname, options?.ask),
    [route, pathname],
  );
  return [values, setSearch];
}

/**
 * What a page keeps with its history entry, for its owner. Undefined when nothing readable is
 * there. The setter returns false while the browser refuses; the page still has the value then.
 */
export function useVisitState<Kind extends VisitKind>(
  kind: Kind,
  owner: VisitOwner | undefined,
): readonly [VisitStateOf<Kind> | undefined, (next: VisitStateOf<Kind>) => boolean] {
  const { route, pathname, state } = usePageAddress(kind);
  return [
    readVisitState(kind, state, pathname, owner),
    (next) => !route || !owner || keepVisitState(kind, route, owner, next),
  ];
}

/** The router as the props that still carry it down from `App`. */
export function useAppRouter(): AppRouter {
  const { page, usage } = useSyncExternalStore(subscribe, currentPlace);
  useEffect(() => start(), []);
  return {
    route: (usage ?? page).route,
    backgroundRoute: usage && page.route,
    usageAppearanceNotice:
      usage !== undefined && ['/settings', '/settings/general'].includes(openedPath()),
    billingReturn: usage?.search === '?billing_return=1' && !usage.hash,
    navigate,
    closeUsage,
  };
}
