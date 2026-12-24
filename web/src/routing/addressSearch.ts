import type { newBotRoute, operationsRoute, sandboxRoute, usageRoute } from './routes';
import { oldTab, parseSearch, stringifySearch } from './search';

/** The part of an address behind the path. A `URL` and `window.location` both have it. */
export interface AddressSearch {
  readonly search: string;
  readonly hash: string;
}

/** The routes that declare search values. */
export type SearchRoute =
  typeof sandboxRoute | typeof operationsRoute | typeof usageRoute | typeof newBotRoute;
/** The search values of a page, and the fragment without `#`. */
export type SearchOf<Route extends SearchRoute> = Route['types']['fullSearchSchema'] & {
  readonly hash: string;
};
export type SearchPatch<Route extends SearchRoute = SearchRoute> = Route extends SearchRoute
  ? Partial<SearchOf<Route>>
  : never;

const emptySearch: AddressSearch = { search: '', hash: '' };

// Every search value is text. The routes give each its type, which TypeScript cannot follow here.
type Values = Readonly<Record<string, string>>;
const validate = (route: SearchRoute, raw: object) =>
  (route.options.validateSearch as (raw: object) => Values)(raw);

function write(route: SearchRoute, patch: Values, at: AddressSearch): AddressSearch {
  const { hash, ...values } = patch;
  const raw = parseSearch(at.search);
  const next = { ...raw, ...validate(route, { ...raw, ...values }) };
  const defaults = validate(route, {});
  return {
    search: stringifySearch(
      Object.fromEntries(Object.entries(next).filter(([name, value]) => value !== defaults[name])),
    ),
    hash: hash === undefined ? at.hash : hash && `#${hash}`,
  };
}

/** Writes values into an address. Defaults are left out, and so is what the page cannot read. */
export const writeSearch = <Route extends SearchRoute>(
  route: Route,
  patch: SearchPatch<Route>,
  at: AddressSearch = emptySearch,
): AddressSearch => write(route, patch as Values, at);

/** The address with the tab of an earlier release replaced, or undefined when it has none. */
export function renewSearch(route: SearchRoute, at: AddressSearch): AddressSearch | undefined {
  const renewed = oldTab(route.options.staticData.oldTabs ?? {}, parseSearch(at.search).tab);
  return renewed && write(route, renewed, at);
}

export function readSearch<Route extends SearchRoute>(
  route: Route,
  address: AddressSearch,
): SearchOf<Route> {
  const { search, hash } = renewSearch(route, address) ?? address;
  return { ...validate(route, parseSearch(search)), hash: hash.slice(1) } as SearchOf<Route>;
}
