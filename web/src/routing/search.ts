import { stripSearchParams, type SearchSchemaInput } from '@tanstack/react-router';

/** Reads one value of an address. What it gives without one is the default. */
type Param<Value extends string> = (raw: string | undefined) => Value;

/** One of a closed set. The first value is the default; anything unknown reads as it. */
export function choice<const Value extends string>(
  initial: Value,
  ...others: readonly Value[]
): Param<Value> {
  return (raw) => others.find((value) => value === raw) ?? initial;
}

/** Free text, cut where the page would. */
export function text(max = Infinity): Param<string> {
  return (raw = '') => raw.slice(0, max);
}

type Values<Params> = {
  readonly [Name in keyof Params]: Params[Name] extends Param<infer Value> ? Value : never;
};

/** What a `tab` of an earlier release means now. `hash` is the fragment without `#`. */
export type OldTabs = Readonly<Record<string, Readonly<Record<string, string>>>>;

/** The search values of a route. Links leave the defaults out. */
export function pageSearch<Params extends Readonly<Record<string, Param<string>>>>(
  params: Params,
  oldTabs: OldTabs = {},
) {
  type Search = Values<Params>;
  const validateSearch = (raw: Partial<Search> & SearchSchemaInput): Search => {
    const given: Readonly<Record<string, string | undefined>> = raw;
    const values = { ...given, ...oldTab(oldTabs, given.tab) };
    // The parameters give every name its value type, which TypeScript cannot follow through entries.
    return Object.fromEntries(
      Object.entries(params).map(([name, read]) => [name, read(values[name])]),
    ) as Search;
  };
  const defaults = validateSearch({} as Partial<Search> & SearchSchemaInput);
  return {
    validateSearch,
    search: { middlewares: [stripSearchParams<Search>(defaults as never)] },
  };
}

export function oldTab(tabs: OldTabs, tab: string | undefined) {
  return tab !== undefined && Object.hasOwn(tabs, tab) ? tabs[tab] : undefined;
}

/**
 * The library would read values as JSON: `item=0123` would lose its zero. An address keeps
 * plain text. The first of several values wins.
 */
export function parseSearch(search: string): Record<string, string> {
  const params = new URLSearchParams(search);
  return Object.fromEntries([...params.keys()].map((name) => [name, params.get(name) ?? '']));
}

export function stringifySearch(values: Readonly<Record<string, unknown>>): string {
  const given = Object.entries(values).filter(([, value]) => value !== undefined);
  const query = new URLSearchParams(given.map(([name, value]) => [name, String(value)])).toString();
  return query && `?${query}`;
}
