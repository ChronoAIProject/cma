import type { Param } from './search';
import { table, type Address, type Page, type Path } from './table';

type Table = typeof table;
export type Kind = keyof Table;

type ParamName<P> = P extends `${string}:${infer Name}/${infer Rest}`
  ? Name | ParamName<Rest>
  : P extends `${string}:${infer Name}`
    ? Name
    : never;

type Accepted<A, Name> = A extends {
  readonly accept: { readonly [N in Name & string]: readonly (infer Value)[] };
}
  ? Value
  : string;

type Entry<A> = A extends string ? { readonly path: A } : A;
/** The fields one address gives its route. */
type Fields<A> = A extends { readonly path: infer P }
  ? { readonly [Name in ParamName<P>]: Accepted<A, Name> } & (A extends {
      readonly fixed: infer Fixed;
    }
      ? Fixed
      : unknown)
  : never;

type FieldName<F> = F extends unknown ? keyof F : never;
/** A route has the fields of one address, never a mixture of two. */
type OneOf<F, All = F> = F extends unknown
  ? F & { readonly [Name in Exclude<FieldName<All>, keyof F>]?: undefined }
  : never;

export type AppRoute = {
  [K in Kind]: { readonly kind: K } & (Table[K] extends { readonly keepsAddress: true }
    ? { readonly pathname: string }
    : OneOf<Fields<Entry<Table[K]['paths'][number]>>>);
}[Kind];

export type DocsView = NonNullable<Extract<AppRoute, { kind: 'docs' }>['view']>;
export type HelpTopic = Exclude<DocsView, 'event_gateway_protocol'>;
export type BotRoute = Extract<AppRoute, { kind: 'bots' | 'bot_new' | 'bot' }>;

export function isBotRoute(route: AppRoute): route is BotRoute {
  return route.kind === 'bots' || route.kind === 'bot_new' || route.kind === 'bot';
}

interface Pattern extends Address, Pick<Page, 'keepsAddress'> {
  readonly kind: Kind;
  readonly alias?: true;
  readonly segments: readonly string[];
  readonly params: readonly string[];
  /** Compared with the address as written, before percent-decoding. */
  readonly verbatim?: true;
}

function compile(kind: Kind, address: Path | Address): Pattern {
  const entry = typeof address === 'string' ? { path: address } : address;
  const segments = entry.path === '/' ? [] : entry.path.slice(1).split('/');
  const params = segments.filter((part) => part.startsWith(':')).map((part) => part.slice(1));
  return { ...entry, kind, segments, params };
}

const pages = Object.entries(table) as readonly (readonly [Kind, Page])[];
const fieldCount = ({ params, fixed = {} }: Pattern) => params.length + Object.keys(fixed).length;

/** Links try the address with the most fields first, and a fixed field before a parameter. */
const links = pages
  .flatMap(([kind, { paths, keepsAddress }]) =>
    paths.map((address): Pattern => ({ ...compile(kind, address), keepsAddress })),
  )
  .sort((a, b) => fieldCount(b) - fieldCount(a) || a.params.length - b.params.length);

/** The parser tries the path with the fewest parameters first. */
const patterns = pages
  .flatMap(([kind, { aliases = [], verbatimAliases = [] }]) => [
    ...aliases.map((path): Pattern => ({ ...compile(kind, path), alias: true })),
    ...verbatimAliases.map((path): Pattern => ({
      ...compile(kind, path),
      alias: true,
      verbatim: true,
    })),
  ])
  .concat(links)
  .sort((a, b) => a.params.length - b.params.length);

function decodeSegment(value: string): string | undefined {
  try {
    const decoded = decodeURIComponent(value);
    return ['', '.', '..'].includes(decoded) || decoded.includes('/') ? undefined : decoded;
  } catch {
    return undefined;
  }
}

function accepts(accepted: RegExp | readonly string[] | undefined, value: string): boolean {
  if (accepted === undefined) return true;
  return accepted instanceof RegExp ? accepted.test(value) : accepted.includes(value);
}

export interface RouteMatch {
  readonly route: AppRoute;
  /** The other address of the page that was used, as the table spells it. */
  readonly alias?: Path;
}

export function matchRoute(pathname: string): RouteMatch {
  const segments =
    pathname === '' || pathname === '/' ? [] : pathname.slice(1).split('/').map(decodeSegment);
  const valid = pathname === '' || (pathname.startsWith('/') && !segments.includes(undefined));
  const match = patterns.find((pattern) => {
    if (pattern.verbatim) return pattern.path === pathname;
    return (
      valid &&
      pattern.segments.length === segments.length &&
      pattern.segments.every((part, index) => {
        const value = segments[index] ?? '';
        return part.startsWith(':')
          ? accepts(pattern.accept?.[part.slice(1)], value)
          : part === value;
      })
    );
  });
  if (!match) return { route: { kind: 'not_found', pathname } };
  const { kind, keepsAddress, fixed, alias, path } = match;
  const params = match.segments.flatMap((part, index) =>
    part.startsWith(':') ? [[part.slice(1), segments[index]]] : [],
  );
  // The table gives every kind its fields, which TypeScript cannot follow through the search.
  const route = (
    keepsAddress ? { kind, pathname } : { kind, ...Object.fromEntries(params), ...fixed }
  ) as AppRoute;
  return { route, ...(alias && { alias: path }) };
}

export function parseRoute(pathname: string): AppRoute {
  return matchRoute(pathname).route;
}

export function routePath(route: AppRoute): string {
  if ('pathname' in route) return route.pathname;
  const fields: Readonly<Record<string, unknown>> = { ...route };
  const hasFields = ({ params, fixed = {} }: Pattern) =>
    params.every((name) => fields[name] !== undefined) &&
    Object.entries(fixed).every(([name, value]) => fields[name] === value);
  const { path } = links
    .filter(({ kind }) => kind === route.kind)
    .reduce((best, next) => (hasFields(best) ? best : next));
  return path.replace(/:(\w+)/g, (_, name: string) => encodeURIComponent(String(fields[name])));
}

/** The part of an address behind the path. A `URL` and `window.location` both have it. */
export interface AddressSearch {
  readonly search: string;
  readonly hash: string;
}

/** The pages that declare `search` in the table. */
export type SearchKind = {
  [K in Kind]: Table[K] extends { readonly search: unknown } ? K : never;
}[Kind];

type Declared<K extends SearchKind> = Table[K]['search'];
export type SearchOf<K extends SearchKind> = {
  readonly [Name in keyof Declared<K>]: Declared<K>[Name] extends Param<infer Value>
    ? Value
    : never;
};
export type SearchPatch<K extends SearchKind = SearchKind> = {
  [Each in K]: Partial<SearchOf<Each>>;
}[K];

const emptySearch: AddressSearch = { search: '', hash: '' };

function applyPatch(
  { search = {} }: Page,
  patch: Readonly<Record<string, string | undefined>>,
  address: AddressSearch,
): AddressSearch {
  const params = new URLSearchParams(address.search);
  let hash = address.hash;
  for (const [name, value] of Object.entries(patch)) {
    const raw = (value && search[name]?.write(value)) || '';
    if (name === 'hash') hash = raw && `#${raw}`;
    else if (raw) params.set(name, raw);
    else params.delete(name);
  }
  const query = params.toString();
  return { search: query && `?${query}`, hash };
}

/** The address with old values replaced, or undefined when it has none. */
export function renewSearch(kind: Kind, address: AddressSearch): AddressSearch | undefined {
  const page: Page = table[kind];
  const params = new URLSearchParams(address.search);
  for (const [name, values] of Object.entries(page.oldSearch ?? {})) {
    const raw = params.get(name);
    if (raw !== null && Object.hasOwn(values, raw))
      return applyPatch(page, values[raw] ?? {}, address);
  }
}

export function readSearch<K extends SearchKind>(kind: K, address: AddressSearch): SearchOf<K> {
  const page: Page = table[kind];
  const { search, hash } = renewSearch(kind, address) ?? address;
  const params = new URLSearchParams(search);
  // The table gives every name its value type, which TypeScript cannot follow through entries.
  return Object.fromEntries(
    Object.entries(page.search ?? {}).map(([name, param]) => [
      name,
      param.read(name === 'hash' ? hash.slice(1) : params.get(name)),
    ]),
  ) as SearchOf<K>;
}

/** Writes the named values into an address. Defaults are left out; everything else stays. */
export function writeSearch(
  kind: Kind,
  patch: SearchPatch,
  address: AddressSearch = emptySearch,
): AddressSearch {
  return applyPatch(table[kind], patch, address);
}

export interface NavigateOptions {
  readonly replace?: boolean;
  /** What the page opens with. */
  readonly search?: SearchPatch;
  /** Open the page of an earlier visit with the search it was left with. */
  readonly restore?: boolean;
  /** Runs once the address has changed, before the page does. */
  readonly onCommit?: () => void;
}

export interface AppRouter {
  readonly route: AppRoute;
  readonly backgroundRoute?: AppRoute;
  readonly usageAppearanceNotice?: boolean;
  readonly billingReturn?: boolean;
  readonly closeUsage?: () => void;
  readonly navigate: (route: AppRoute, options?: NavigateOptions) => void;
}
