import { matchesTabRecoveryScope } from '../state/recoveryScope';
import { fields, type Fields } from './history';
import { inventoryStatuses } from './inventoryStatus';
import { readCursors } from './inventoryVisit';

/** The account whose state it is, with the sign-in it was verified in. */
export interface VisitOwner {
  readonly owner: string;
  readonly signOutNotice?: string | null;
}

/** Reads one value of a history entry. `undefined` makes the whole record unreadable. */
type Stored<Value> = (value: unknown) => Value | undefined;

const storedChoice =
  <const Value extends string>(...values: readonly Value[]): Stored<Value> =>
  (stored) =>
    values.find((value) => value === stored);

const storedText =
  (max = Infinity): Stored<string> =>
  (stored) =>
    typeof stored === 'string' && stored.length <= max ? stored : undefined;

/**
 * What a page keeps with its history entry. Back and a reload find it again, for the account
 * that left it, and it never appears in an address that can be shared.
 */
const kept = {
  inventory: {
    key: 'inventoryVisit',
    /** The record also names its page and the sign-in in which the account was verified. */
    verified: true,
    state: {
      status: storedChoice('all', ...inventoryStatuses),
      origin: storedText(),
      channel: storedText(),
      cursors: readCursors,
    },
  },
  artifacts: {
    key: 'artifactLibrary',
    verified: false,
    state: { scope: storedChoice('all', 'owned', 'shared'), query: storedText(160) },
  },
} as const;

type Kept = typeof kept;
export type VisitKind = keyof Kept;
export type VisitStateOf<Kind extends VisitKind> = {
  readonly [Name in keyof Kept[Kind]['state']]: Kept[Kind]['state'][Name] extends Stored<
    infer Value
  >
    ? Value
    : never;
};

/** Whether the account that reads a record is the one that left it. */
function belongs(kind: VisitKind, saved: unknown, path: string, { owner }: VisitOwner): boolean {
  const { version, path: savedPath, scope, viewer } = fields(saved);
  if (!kept[kind].verified) return viewer === owner;
  return (
    version === 1 &&
    savedPath === path &&
    fields(scope).owner === owner &&
    matchesTabRecoveryScope(scope)
  );
}

function values(kind: VisitKind, saved: unknown): Fields | undefined {
  const read = Object.entries<Stored<unknown>>(kept[kind].state).map(
    ([name, stored]) => [name, stored(fields(saved)[name])] as const,
  );
  return read.some(([, value]) => value === undefined) ? undefined : Object.fromEntries(read);
}

/** What the page kept with a history entry, when its owner reads it on the same page. */
export function readVisitState<Kind extends VisitKind>(
  kind: Kind,
  entry: unknown,
  path: string,
  owner: VisitOwner | undefined,
): VisitStateOf<Kind> | undefined {
  const saved = fields(entry)[kept[kind].key];
  if (owner && belongs(kind, saved, path, owner))
    // The declaration gives every name its type, which TypeScript cannot follow through entries.
    return values(kind, saved) as VisitStateOf<Kind> | undefined;
}

/** The history entry with the state of its page, or undefined when `owner` may not leave any. */
export function writeVisitState<Kind extends VisitKind>(
  kind: Kind,
  entry: unknown,
  path: string,
  owner: VisitOwner,
  next: VisitStateOf<Kind>,
): Fields | undefined {
  const saved = {
    ...(kept[kind].verified
      ? { version: 1, path, scope: { owner: owner.owner, signOutNotice: owner.signOutNotice } }
      : { viewer: owner.owner }),
    ...values(kind, next),
  };
  if (belongs(kind, saved, path, owner)) return { ...fields(entry), [kept[kind].key]: saved };
}

/** What belongs to one page and one visit. `inventoryStatus` is from a release that did not name the owner. */
const own = new Set<string>([
  ...Object.values(kept).map(({ key }) => key),
  'inventoryStatus',
  'visit',
  'usage',
  '__tempLocation',
]);

/** The fields of a history entry that the page replacing it takes over. */
export const withoutVisitState = (entry: unknown): Fields =>
  Object.fromEntries(Object.entries(fields(entry)).filter(([key]) => !own.has(key)));
