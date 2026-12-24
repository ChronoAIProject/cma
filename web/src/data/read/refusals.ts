import { ApiError } from '@cma/client';
import { hashKey, notifyManager, type QueryClient, type QueryMeta } from '@tanstack/react-query';
import { useCallback, useEffect, useSyncExternalStore } from 'react';
import type { ReadAccount } from './account';
import { elapsed, now, type Moment } from './clock';
import { askAgain } from './askAgain';
import type { Answer } from './request';
import type { IsRefused, Resource } from './spec';

const refusalStatuses = [401, 403, 404, 410] as const;
export type RefusalStatus = (typeof refusalStatuses)[number];
export type RefusalError = ApiError & { readonly status: RefusalStatus };

export function isRefusal(error: unknown): error is RefusalError {
  return error instanceof ApiError && refusalStatuses.some((status) => status === error.status);
}

/** A read as the parts see it that `useRead` and `useReadPages` share. */
export interface OpenRead {
  readonly queryHash: string;
  /** The same for every input of the endpoint. */
  readonly endpoint: string;
  /** What the value belongs to. It is hidden with that. */
  readonly resource: Resource | undefined;
  /** Whether a refusal of the read is a refusal of the resource. */
  readonly covers: boolean;
  /** Keep the read open without showing it. Returns how to close it. */
  readonly watch: (account: ReadAccount) => () => void;
}

/** What `requestAnswer` needs to know about the value as well. */
export interface OpenReadOf<T> extends OpenRead {
  /** Ask about every resource that the value names. Missing if it can name none. */
  readonly rows: ((value: T, isRefused: IsRefused) => void) | undefined;
}

export const metaOf = ({ resource, covers, rows }: OpenReadOf<never>): QueryMeta => ({
  resource,
  covers,
  hasRows: rows !== undefined,
});

/** The server refused a read. Only a success of the same read ends that. */
interface Refusal {
  readonly read: OpenRead;
  readonly error: RefusalError;
  /** When the server was last asked about it. */
  asked: Moment;
  /** How long a list has to wait before it can cause the next check. */
  pause: number;
}

const firstPause = 10_000;
const longestPause = 300_000;
/** A page asks for a resource and its parts at the same time. */
const justNow = 5_000;

declare module '@tanstack/react-query' {
  interface Register {
    queryMeta: {
      readonly resource?: Resource;
      readonly covers?: boolean;
      /** The value names resources that other reads can find to be refused. */
      readonly hasRows?: boolean;
    };
  }
}

/** All refusals of one account. */
interface Ledger {
  refusals: readonly Refusal[];
  readonly listeners: Set<() => void>;
}

// Not in the query cache, where a read ends with its last page and any reset empties it.
const ledgers = new WeakMap<QueryClient, Map<string, Ledger>>();

function ledgerOf({ cache, key }: ReadAccount): Ledger {
  let accounts = ledgers.get(cache);
  if (!accounts) ledgers.set(cache, (accounts = new Map()));
  // Every sign-in has a key of its own, so it starts without refusals.
  const account = hashKey(key);
  let ledger = accounts.get(account);
  if (!ledger) accounts.set(account, (ledger = { refusals: [], listeners: new Set() }));
  return ledger;
}

function replace(ledger: Ledger, refusals: readonly Refusal[]) {
  ledger.refusals = refusals;
  // Together with what the query cache has to announce about the same answer.
  for (const notify of ledger.listeners) notifyManager.schedule(notify);
}

// From the innermost to the outermost. The first one that is given is the resource itself.
const kinds = ['agent', 'workspace', 'sandbox', 'bot', 'document'] as const;
type Place = Partial<Record<(typeof kinds)[number], string>>;
const kindOf = (place: Place) => kinds.find((kind) => place[kind] !== undefined);

/** Whether the place is the given resource or lies inside it. */
function isWithin(place: Place, resource: Place) {
  const kind = kindOf(resource);
  return kind !== undefined && place[kind] === resource[kind];
}

const isSame = (place: Place, resource: Place) =>
  kindOf(place) === kindOf(resource) && isWithin(place, resource);

/** Whether a refusal of the read hides the resource. */
const isCovered = (resource: Resource | undefined, { covers, resource: refused }: OpenRead) =>
  covers && resource !== undefined && refused !== undefined && isSame(resource, refused);

export function refuse(account: ReadAccount, read: OpenRead, error: RefusalError) {
  const { cache, key } = account;
  const ledger = ledgerOf(account);
  const known = ledger.refusals.find((refusal) => refusal.read.queryHash === read.queryHash);
  if (known?.error.status === error.status) {
    known.asked = now();
    return;
  }
  replace(ledger, [
    ...ledger.refusals.filter((refusal) => refusal !== known),
    { read, error, asked: now(), pause: 0 },
  ]);
  // Access can come back with fewer rights, and a list in pages comes back page by page.
  // What was read before must not appear in the meantime.
  cache.getQueryCache().get(read.queryHash)?.setState({ data: undefined });

  const { covers, resource } = read;
  if (!resource) return;
  if (!covers) {
    // The part may be refused because the whole resource is. Ask, unless that was just confirmed.
    void cache.invalidateQueries(
      {
        queryKey: key,
        predicate: ({ meta, state }) => {
          const { at } = (state.data as Answer<unknown> | undefined) ?? {};
          const whole = meta?.covers && meta.resource;
          return !!whole && isSame(whole, resource) && !!at && elapsed(at) > justNow;
        },
      },
      { cancelRefetch: false },
    );
    return;
  }
  if (!['sandbox', 'workspace'].includes(kindOf(resource) ?? '')) return;
  // What lies inside can be granted by itself, or it was visible only through this resource.
  // Only the server knows, so ask again about all of it. A list can name some of it too.
  void cache.invalidateQueries({
    queryKey: key,
    predicate: ({ queryHash, meta }) => {
      const place = meta?.resource;
      if (queryHash === read.queryHash || isCovered(place, read)) return false;
      return meta?.hasRows === true || (place !== undefined && isWithin(place, resource));
    },
  });
}

/** The server answers the read again. Whatever its refusal took away is asked for again. */
export function lift(account: ReadAccount, lifted: OpenRead) {
  const { queryHash } = lifted;
  const ledger = ledgerOf(account);
  const others = ledger.refusals.filter(({ read }) => read.queryHash !== queryHash);
  if (others.length === ledger.refusals.length) return;
  replace(ledger, others);
  if (!lifted.covers) return;
  const { cache, key } = account;
  // The same goes for everything that the refusal has hidden.
  void cache.resetQueries({
    queryKey: key,
    predicate: (query) => query.queryHash !== queryHash && isCovered(query.meta?.resource, lifted),
  });
  void cache.invalidateQueries({
    queryKey: key,
    predicate: (query) => query.queryHash !== queryHash && query.meta?.hasRows === true,
  });
}

/**
 * A list that was asked for after a refusal and still names the resource contradicts it. The row
 * stays hidden, so nobody can open the resource to find out. That is why the refused read is asked
 * again, for all lists together and less and less often.
 */
export function recheckRows(
  account: ReadAccount,
  asked: Moment,
  visit: (isRefused: IsRefused) => void,
) {
  for (const refusal of ledgerOf(account).refusals) {
    const { read, error } = refusal;
    // 410 says that the resource will not come back.
    if (error.status === 410 || asked.steady <= refusal.asked.steady) continue;
    if (elapsed(refusal.asked) < refusal.pause) continue;
    let named = false;
    visit((resource) => {
      named ||= isCovered(resource, read);
      return false;
    });
    if (!named) continue;
    refusal.asked = now();
    refusal.pause = Math.min(Math.max(refusal.pause * 2, firstPause), longestPause);
    const close = read.watch(account);
    void askAgain(account, read.queryHash).finally(close);
  }
}

/** What the account is refused, as far as it concerns this read. */
export function useRefusals(account: ReadAccount, { queryHash, resource }: OpenRead) {
  const ledger = ledgerOf(account);
  const subscribe = useCallback(
    (notify: () => void) => {
      ledger.listeners.add(notify);
      return () => void ledger.listeners.delete(notify);
    },
    [ledger],
  );
  const refusals = useSyncExternalStore(subscribe, () => ledger.refusals);
  const own = refusals.find(({ read }) => read.queryHash === queryHash);
  const refusal = own ?? refusals.find(({ read }) => isCovered(resource, read));

  // The refused read may have no page any more. As long as this page shows its refusal,
  // it keeps that read open, because only that read can end it.
  const elsewhere = own ? undefined : refusal?.read;
  useEffect(() => elsewhere?.watch(account), [elsewhere, account]);

  const isRefused: IsRefused = useCallback(
    (row) => refusals.some(({ read }) => isCovered(row, read)),
    [refusals],
  );
  return { error: refusal?.error, elsewhere, isRefused };
}
