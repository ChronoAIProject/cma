import { parseRoute, type AppRoute } from './routes';

const queryChanged = 'cma:route-query';

export function subscribeRouteSearch(listener: () => void) {
  const events = ['popstate', 'cma:navigate', queryChanged];
  for (const event of events) window.addEventListener(event, listener);
  return () => {
    for (const event of events) window.removeEventListener(event, listener);
  };
}

/** A retained surface may only edit the query of its own current route. */
export function replaceRouteSearch(kind: AppRoute['kind'], query: string) {
  const { pathname, hash } = window.location;
  if (parseRoute(pathname).kind !== kind) return;
  window.history.replaceState(
    window.history.state,
    '',
    pathname + (query ? '?' + query : '') + hash,
  );
  window.dispatchEvent(new Event(queryChanged));
}
