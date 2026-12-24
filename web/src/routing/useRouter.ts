import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from 'react';
import { router, type SearchChange } from './router';
import {
  readSearch,
  type AddressSearch,
  type AppRoute,
  type AppRouter,
  type Kind,
  type SearchKind,
  type SearchOf,
} from './routes';
import { readVisitState, type VisitKind, type VisitOwner, type VisitStateOf } from './visitState';

export function useRoute(): AppRoute {
  return useSyncExternalStore(router.subscribe, router.visit).route;
}

export function useNavigate(): AppRouter['navigate'] {
  return router.navigate;
}

interface PageAddress extends AddressSearch {
  /** The page shows and has the address itself. */
  readonly shown: boolean;
  readonly pathname: string;
  readonly state: unknown;
  readonly route?: AppRoute;
}

const nowhere: PageAddress = { shown: false, pathname: '', search: '', hash: '', state: null };

/** Follows the address of a page, and stays with the last one while another page has it. */
function followPage(kind: Kind) {
  let page = nowhere;
  return () => {
    const { visit, ...at } = router.location();
    const { background } = visit;
    const next: PageAddress =
      visit.route.kind === kind
        ? { ...at, shown: true, route: visit.route }
        : background?.route.kind === kind
          ? { ...background, shown: false, state: at.state }
          : { ...page, shown: false };
    if ((Object.keys(next) as (keyof PageAddress)[]).some((name) => next[name] !== page[name]))
      page = next;
    return page;
  };
}

/** The address of a page as `useSearch` reads it, for links that keep the rest of it. */
export function usePageAddress(kind: Kind): PageAddress {
  const [read] = useState(() => followPage(kind));
  return useSyncExternalStore(router.subscribe, read);
}

/**
 * What a page keeps in its address. A page behind another one, or in a hidden portal,
 * has the values it was left with and cannot change the address of the page that shows.
 */
export function useSearch<K extends SearchKind>(
  kind: K,
): readonly [SearchOf<K>, (patch: SearchChange<K>, options?: { readonly ask: boolean }) => void] {
  const { shown, pathname, search, hash } = usePageAddress(kind);
  const values = useMemo(() => readSearch(kind, { search, hash }), [kind, search, hash]);
  useEffect(() => {
    if (shown) router.renewAddress(kind);
  }, [kind, shown, search]);
  const setSearch = useCallback(
    (patch: SearchChange<K>, options?: { readonly ask: boolean }) => {
      router.setSearch(kind, patch, pathname, options?.ask);
    },
    [kind, pathname],
  );
  return [values, setSearch];
}

/**
 * What a page keeps with its history entry, for its owner. Undefined when nothing readable is
 * there. The setter returns false when the browser refuses; the page still has the value then.
 */
export function useVisitState<K extends VisitKind>(
  kind: K,
  owner: VisitOwner | undefined,
): readonly [VisitStateOf<K> | undefined, (next: VisitStateOf<K>) => boolean] {
  const { route, pathname, state } = usePageAddress(kind);
  return [
    readVisitState(kind, state, pathname, owner),
    (next) => !route || !owner || router.setVisitState(kind, route, owner, next),
  ];
}

/** The router as the props that still carry it down from `App`. */
export function useAppRouter(): AppRouter {
  const { route, background, alias, billingReturn } = useSyncExternalStore(
    router.subscribe,
    router.visit,
  );
  useEffect(() => router.start(), []);
  return {
    route,
    backgroundRoute: background?.route,
    usageAppearanceNotice: alias === '/settings' || alias === '/settings/general',
    billingReturn,
    navigate: router.navigate,
    closeUsage: router.closeUsage,
  };
}
