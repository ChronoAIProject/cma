import { matchesTabRecoveryScope } from '../state/recoveryScope';
import type { Kind } from './routes';
import type { Stored } from './stored';
import { table, type Page } from './table';

/** The account whose state it is, with the sign-in it was verified in. */
export interface VisitOwner {
  readonly owner: string;
  readonly signOutNotice?: string | null;
}

type Table = typeof table;
/** The pages that declare `visit` in the table. */
export type VisitKind = {
  [K in keyof Table]: Table[K] extends { readonly visit: unknown } ? K : never;
}[keyof Table];
export type VisitStateOf<K extends VisitKind> = {
  readonly [
    Name in keyof Table[K]['visit']['state']
  ]: Table[K]['visit']['state'][Name] extends Stored<infer Value> ? Value : never;
};

const record = (value: unknown): Readonly<Record<string, unknown>> =>
  value && typeof value === 'object' ? (value as Record<string, unknown>) : {};

const declared = (kind: Kind) => (table[kind] as Page).visit;

/** Whether the account that reads a record is the one that left it. */
function belongs(kind: VisitKind, saved: unknown, path: string, { owner }: VisitOwner): boolean {
  const { version, path: savedPath, scope, viewer } = record(saved);
  if (!declared(kind)?.verified) return viewer === owner;
  return (
    version === 1 &&
    savedPath === path &&
    record(scope).owner === owner &&
    matchesTabRecoveryScope(scope)
  );
}

function values(kind: VisitKind, saved: unknown): Record<string, unknown> | undefined {
  const read = Object.entries(declared(kind)?.state ?? {}).map(
    ([name, stored]) => [name, stored(record(saved)[name])] as const,
  );
  return read.some(([, value]) => value === undefined) ? undefined : Object.fromEntries(read);
}

/** What the page kept with a history entry, when its owner reads it on the same page. */
export function readVisitState<K extends VisitKind>(
  kind: K,
  entry: unknown,
  path: string,
  owner: VisitOwner | undefined,
): VisitStateOf<K> | undefined {
  const saved = record(entry)[table[kind].visit.key];
  if (owner && belongs(kind, saved, path, owner))
    // The table gives every name its value type, which TypeScript cannot follow through entries.
    return values(kind, saved) as VisitStateOf<K> | undefined;
}

/** The history entry with the state of its page, or undefined when `owner` may not leave any. */
export function writeVisitState<K extends VisitKind>(
  kind: K,
  entry: unknown,
  path: string,
  owner: VisitOwner,
  next: VisitStateOf<K>,
): Record<string, unknown> | undefined {
  const saved = {
    ...(declared(kind)?.verified
      ? { version: 1, path, scope: { owner: owner.owner, signOutNotice: owner.signOutNotice } }
      : { viewer: owner.owner }),
    ...values(kind, next),
  };
  if (belongs(kind, saved, path, owner))
    return { ...record(entry), [table[kind].visit.key]: saved };
}

const keys = Object.values<Page>(table).flatMap(({ visit }) => (visit ? [visit.key] : []));

/** What the entry of Your usage takes over from the page that stays behind it. */
export function visitStateBehind(kind: Kind, entry: unknown): Record<string, unknown> {
  const visit = declared(kind);
  return visit?.behindUsage ? { [visit.key]: record(entry)[visit.key] } : {};
}

/** The fields of a history entry that another page may take over. */
export function withoutVisitState(entry: unknown): Record<string, unknown> {
  // `inventoryStatus` is from a release that did not name the owner.
  const dropped = [...keys, 'inventoryStatus'];
  return Object.fromEntries(
    Object.entries(record(entry)).filter(([key]) => !dropped.includes(key)),
  );
}
