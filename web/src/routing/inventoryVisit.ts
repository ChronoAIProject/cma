import { tabRecoveryScope } from '../state/recoveryScope';
import type { VisitOwner } from './visitState';

/** The account that this tab verified last, when it is the one that is signed in. */
export function inventoryOwner(
  subject: string | undefined,
  scope = tabRecoveryScope(),
): VisitOwner | undefined {
  if (subject && scope?.owner === subject)
    return { owner: subject, signOutNotice: scope.signOutNotice };
}

const encoder = new TextEncoder();

export function isInventoryContinuation(value: unknown, previous?: string): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    !/^\p{White_Space}|\p{White_Space}$/u.test(value) &&
    !/[\uD800-\uDFFF]/u.test(value) &&
    encoder.encode(value).length <= 256 &&
    (previous === undefined || previous < value)
  );
}

/** The pages before this one. A broken list starts again at the first page. */
export function readCursors(value: unknown): readonly string[] {
  if (!Array.isArray(value)) return [];
  const cursors: string[] = [];
  for (const cursor of value) {
    if (!isInventoryContinuation(cursor, cursors.at(-1))) return [];
    cursors.push(cursor);
  }
  return cursors;
}
