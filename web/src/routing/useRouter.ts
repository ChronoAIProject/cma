import { useCallback, useEffect, useState, useSyncExternalStore } from 'react';
import { router } from './router';
import {
  readSearch,
  type AppRoute,
  type AppRouter,
  type SearchKind,
  type SearchOf,
  type SearchPatch,
} from './routes';

export function useRoute(): AppRoute {
  return useSyncExternalStore(router.subscribe, router.visit).route;
}

export function useNavigate(): AppRouter['navigate'] {
  return router.navigate;
}

/** Follows the address of a page, and stays with the last one while another page has it. */
function pageSearch<K extends SearchKind>(kind: K) {
  const none = { pathname: '', search: '', hash: '' };
  let page = { ...none, values: readSearch(kind, none) };
  return () => {
    const { visit, ...address } = router.location();
    const { pathname, search, hash } =
      visit.route.kind === kind
        ? address
        : visit.background?.route.kind === kind
          ? visit.background
          : page;
    if (pathname !== page.pathname || search !== page.search || hash !== page.hash)
      page = { pathname, search, hash, values: readSearch(kind, { search, hash }) };
    return page;
  };
}

/**
 * What a page keeps in its address. A page behind another one, or in a hidden portal,
 * has the values it was left with and cannot change the address of the page that shows.
 */
export function useSearch<K extends SearchKind>(
  kind: K,
): readonly [SearchOf<K>, (patch: SearchPatch<K>) => void] {
  const [read] = useState(() => pageSearch(kind));
  const page = useSyncExternalStore(router.subscribe, read);
  const { pathname } = page;
  useEffect(() => router.renewAddress(kind), [kind, page]);
  const setSearch = useCallback(
    (patch: SearchPatch<K>) => router.setSearch(kind, patch, pathname),
    [kind, pathname],
  );
  return [page.values, setSearch];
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
