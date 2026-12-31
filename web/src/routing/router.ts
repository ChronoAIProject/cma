import { createRouter } from '@tanstack/react-router';
import { history } from './history';
import { currentPath } from './oldAddresses';
import { routeTree, type AppRoute } from './routes';
import { parseSearch, stringifySearch } from './search';

/** Reads nothing from the browser until something asks for the address. */
export const router = createRouter({
  routeTree,
  history,
  parseSearch,
  stringifySearch,
  caseSensitive: true,
});

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router;
  }
}

/** The page of a path as written. It goes with `AppRoute`. */
export function parseRoute(pathname: string): AppRoute {
  const path = currentPath(pathname) || '/';
  const location = router.parseLocation({
    href: path,
    pathname: path,
    search: '',
    hash: '',
    state: { __TSR_index: 0 },
  });
  const [, params, found] = router.getMatchedRoutes(location.pathname);
  // The library gives an unknown path the nearest page, with the rest of the path in `**`.
  const known = /^\/(?!\/)\S*$/.test(path) && !('**' in params);
  const page = known ? found?.options.staticData : undefined;
  if (!page) return { kind: 'not_found', pathname };
  // The declarations give every kind its fields, which TypeScript cannot follow through a match.
  return (
    page.keepsAddress
      ? { kind: page.kind, pathname }
      : { kind: page.kind, ...params, ...page.fields }
  ) as AppRoute;
}
