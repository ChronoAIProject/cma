import { useCallback, useEffect, useRef, useState } from 'react';
import { browserHistory } from './browserHistory';
import { inventoryEntry, recordInventoryArrival, retireInventoryArrival } from './inventoryVisit';
import { table, type Address, type Page, type Path } from './table';

type Table = typeof table;
type Kind = keyof Table;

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
    ...aliases.map((path) => compile(kind, path)),
    ...verbatimAliases.map((path): Pattern => ({ ...compile(kind, path), verbatim: true })),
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

export function parseRoute(pathname: string): AppRoute {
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
  if (!match) return { kind: 'not_found', pathname };
  const { kind, keepsAddress, fixed } = match;
  const params = match.segments.flatMap((part, index) =>
    part.startsWith(':') ? [[part.slice(1), segments[index]]] : [],
  );
  // The table gives every kind its fields, which TypeScript cannot follow through the search.
  return (
    keepsAddress ? { kind, pathname } : { kind, ...Object.fromEntries(params), ...fixed }
  ) as AppRoute;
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

export interface AppRouter {
  readonly route: AppRoute;
  readonly backgroundRoute?: AppRoute;
  readonly usageAppearanceNotice?: boolean;
  readonly billingReturn?: boolean;
  readonly closeUsage?: () => void;
  readonly navigate: (
    route: AppRoute,
    options?: { readonly replace?: boolean; readonly onCommit?: () => void },
  ) => void;
}

interface RouteState {
  readonly billingReturn?: boolean;
  readonly route: AppRoute;
  readonly backgroundRoute?: AppRoute;
  readonly usageAppearanceNotice?: boolean;
}
const SAFE_USAGE_BACKGROUND: AppRoute = { kind: 'agent_manager' };

function savedBackground(): AppRoute | undefined {
  const value: unknown = window.history.state?.usageBackground;
  if (typeof value !== 'string' || !value.startsWith('/') || value.startsWith('//')) return;
  const route = parseRoute(new URL(value, window.location.origin).pathname);
  return route.kind === 'usage' || route.kind === 'not_found' ? undefined : route;
}

/** Retired URLs replace their entry; Back never repeats the redirect. */
function currentRoute(): RouteState {
  const path = window.location.pathname;
  const route = parseRoute(path);
  if (route.kind === 'inventory') recordInventoryArrival(route, routePath(route));
  const usageAppearanceNotice = path === '/settings' || path === '/settings/general';
  if (
    path === '/console' ||
    path === '/event-gateway/legacy-console' ||
    path === '/developer' ||
    path === '/settings' ||
    (path.startsWith('/settings/') && route.kind === 'usage')
  ) {
    window.history.replaceState(
      window.history.state,
      '',
      routePath(route) + window.location.search + window.location.hash,
    );
  }
  return {
    route,
    usageAppearanceNotice,
    billingReturn:
      path === '/usage' && window.location.search === '?billing_return=1' && !window.location.hash,
    backgroundRoute:
      route.kind === 'usage' ? (savedBackground() ?? SAFE_USAGE_BACKGROUND) : undefined,
  };
}

export function useAppRouter(): AppRouter {
  const [state, setState] = useState<RouteState>(currentRoute);
  const committedRoute = useRef(state.route);
  const history = useRef<ReturnType<typeof browserHistory> | undefined>(undefined);
  const controller = useCallback(() => {
    if (history.current) return history.current;
    const path = window.location.pathname;
    const initial = parseRoute(path);
    const needsInventoryMarker =
      initial.kind === 'inventory' && routePath(initial) === path && !inventoryEntry(path);
    const publish = () => {
      retireInventoryArrival(committedRoute.current);
      const next = currentRoute();
      committedRoute.current = next.route;
      setState((previous) => {
        if (next.backgroundRoute && routePath(next.backgroundRoute) === routePath(previous.route))
          return { ...next, backgroundRoute: previous.route };
        return next;
      });
    };
    history.current = browserHistory(publish);
    if (needsInventoryMarker) publish();
    return history.current;
  }, []);
  useEffect(() => {
    controller();
    return () => {
      history.current?.dispose();
      history.current = undefined;
    };
  }, [controller]);

  const navigate = useCallback<AppRouter['navigate']>(
    (next, options) => {
      const current = parseRoute(window.location.pathname);
      const opening = next.kind === 'usage' && current.kind !== 'usage';
      const background = opening
        ? window.location.pathname + window.location.search + window.location.hash
        : undefined;
      const path = routePath(next);
      const historyState =
        next.kind === 'usage'
          ? opening
            ? {
                usageBackground: background,
                ...(current.kind === 'artifacts' && {
                  artifactLibrary: window.history.state?.artifactLibrary,
                }),
              }
            : window.history.state
          : null;
      if (current.kind === 'usage' && next.kind === 'usage' && !options?.replace) return;
      controller().navigate(
        path,
        historyState,
        options?.replace,
        options?.onCommit,
        next.kind === 'inventory' || current.kind === 'inventory',
      );
    },
    [controller],
  );

  const closeUsage = useCallback(() => {
    if (savedBackground() && window.history.length > 1) window.history.back();
    else navigate(SAFE_USAGE_BACKGROUND, { replace: true });
  }, [navigate]);
  return { ...state, navigate, closeUsage };
}
