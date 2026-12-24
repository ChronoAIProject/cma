import { ApiError } from '@cma/client';
import { hashKey, notifyManager, type QueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useSyncExternalStore } from 'react';
import type { ReadAccount } from './account';
import { elapsed, now, type Moment } from './clock';
import { askAgain } from './askAgain';
import type { About, IsRefused } from './spec';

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
  readonly about?: About;
  /** Keep the read open without showing it. Returns how to close it. */
  readonly watch: (account: ReadAccount) => () => void;
}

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

declare module '@tanstack/react-query' {
  interface Register {
    queryMeta: {
      readonly about?: About;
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

/** Whether the resource is the refused one or lies inside it. */
function isWithin(resource: Place | undefined, refused: Place | undefined): boolean {
  const kind = refused && kinds.find((name) => refused[name] !== undefined);
  return kind !== undefined && resource?.[kind] === refused?.[kind];
}

export function refuse(account: ReadAccount, read: OpenRead, error: RefusalError) {
  const ledger = ledgerOf(account);
  const known = ledger.refusals.find((refusal) => refusal.read.queryHash === read.queryHash);
  if (known?.error.status === error.status) known.asked = now();
  else
    replace(ledger, [
      ...ledger.refusals.filter((refusal) => refusal !== known),
      { read, error, asked: now(), pause: 0 },
    ]);
}

/** The server answers the read again. Whatever its refusal took away is asked for again. */
export function lift(account: ReadAccount, { queryHash, about }: OpenRead) {
  const ledger = ledgerOf(account);
  const others = ledger.refusals.filter(({ read }) => read.queryHash !== queryHash);
  if (others.length === ledger.refusals.length) return;
  replace(ledger, others);
  if (!about) return;
  const { cache, key } = account;
  // Access can come back with fewer rights, so what was read before the refusal is not shown.
  void cache.resetQueries({
    queryKey: key,
    predicate: (query) => query.queryHash !== queryHash && isWithin(query.meta?.about, about),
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
      named ||= isWithin(resource, read.about);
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
export function useRefusals(account: ReadAccount, queryHash: string, about: About | undefined) {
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
  const refusal = own ?? refusals.find(({ read }) => isWithin(about, read.about));

  // The refused read may have no page any more. As long as this page shows its refusal,
  // it keeps that read open, because only that read can end it.
  const elsewhere = own ? undefined : refusal?.read;
  useEffect(() => elsewhere?.watch(account), [elsewhere, account]);

  const isRefused: IsRefused = useCallback(
    (resource) => refusals.some(({ read }) => isWithin(resource, read.about)),
    [refusals],
  );
  return { error: refusal?.error, elsewhere, isRefused };
}
