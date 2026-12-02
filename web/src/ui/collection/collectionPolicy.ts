import type { CollectionItem } from './types';

export interface CollectionModel<K extends string> {
  readonly items: readonly CollectionItem<K>[];
  readonly byKey: ReadonlyMap<K, CollectionItem<K>>;
}

export function collectionModel<K extends string>(
  items: readonly CollectionItem<K>[],
  strict: boolean,
): CollectionModel<K> {
  const byKey = new Map<K, CollectionItem<K>>();
  const duplicates = new Set<K>();
  for (const item of items) {
    if (byKey.has(item.key)) duplicates.add(item.key);
    byKey.set(item.key, item);
  }
  if (strict && duplicates.size > 0) throw new Error('Collection item keys must be unique.');

  const validity = new Map<K, boolean>();
  function valid(item: CollectionItem<K>): boolean {
    const known = validity.get(item.key);
    if (known !== undefined) return known;
    // Mark a node while visiting it so a cycle invalidates the entire branch.
    validity.set(item.key, false);
    const parent = item.parent === undefined ? undefined : byKey.get(item.parent);
    const result =
      !duplicates.has(item.key) &&
      (item.parent === undefined || (parent !== undefined && valid(parent)));
    validity.set(item.key, result);
    return result;
  }
  const usable = items.filter(valid);
  if (strict && usable.length !== items.length) {
    throw new Error('Collection parents must exist and must not form a cycle.');
  }
  return { items: usable, byKey: new Map(usable.map((item) => [item.key, item])) };
}

export function initialKey<K extends string>(model: CollectionModel<K>, selected?: K) {
  return selected !== undefined && model.byKey.has(selected) ? selected : model.items[0]?.key;
}

export function reconcileKey<K extends string>(
  previous: CollectionModel<K>,
  current: CollectionModel<K>,
  key: K | undefined,
): K | undefined {
  if (key === undefined) return initialKey(current);
  if (current.byKey.has(key)) return key;
  // A surviving collapsed ancestor owns the removal. Other removals use the
  // previous visual order so a reorder cannot redirect focus unpredictably.
  let parent = previous.byKey.get(key)?.parent;
  while (parent !== undefined) {
    if (current.byKey.get(parent)?.expanded === false) return parent;
    parent = previous.byKey.get(parent)?.parent;
  }
  const at = previous.items.findIndex((item) => item.key === key);
  return (
    previous.items.slice(at + 1).find((item) => current.byKey.has(item.key))?.key ??
    previous.items
      .slice(0, Math.max(at, 0))
      .reverse()
      .find((item) => current.byKey.has(item.key))?.key ??
    initialKey(current)
  );
}

type Intent<K> =
  | { kind: 'move'; keys: readonly K[] }
  | { kind: 'expand'; key: K; expanded: boolean }
  | { kind: 'activate' | 'actions'; key: K }
  | { kind: 'none' };

export function keyIntent<K extends string>(
  model: CollectionModel<K>,
  key: K | undefined,
  pressed: string,
  mode: 'tree' | 'listbox' | 'input',
  shift: boolean,
): Intent<K> | undefined {
  const at = model.items.findIndex((item) => item.key === key);
  const item = model.items[at];
  const keys = model.items.map((entry) => entry.key);
  const move = (candidates: readonly K[]): Intent<K> => ({ kind: 'move', keys: candidates });
  const single = (candidate: K | undefined): Intent<K> =>
    candidate === undefined ? { kind: 'none' } : move([candidate]);
  switch (pressed) {
    case 'ArrowDown':
      return move(
        mode === 'input' ? [...keys.slice(at + 1), ...keys.slice(0, at + 1)] : keys.slice(at + 1),
      );
    case 'ArrowUp': {
      const before = keys.slice(0, Math.max(at, 0)).reverse();
      return move(
        mode === 'input' ? [...before, ...keys.slice(Math.max(at, 0)).reverse()] : before,
      );
    }
    case 'Home':
      return mode === 'input' ? undefined : move(keys);
    case 'End':
      return mode === 'input' ? undefined : move(keys.reverse());
    case 'ArrowRight':
      if (mode !== 'tree') return undefined;
      return item?.expanded === false
        ? { kind: 'expand', key: item.key, expanded: true }
        : move(
            model.items
              .filter((child) => child.parent === key && key !== undefined)
              .map((child) => child.key),
          );
    case 'ArrowLeft':
      if (mode !== 'tree') return undefined;
      return item?.expanded === true
        ? { kind: 'expand', key: item.key, expanded: false }
        : single(item?.parent);
    case 'Enter':
    case ' ':
      if (mode === 'input' && pressed !== 'Enter') return undefined;
      return item && !item.disabled ? { kind: 'activate', key: item.key } : { kind: 'none' };
    case 'ContextMenu':
    case 'F10':
      if (mode !== 'tree' || (pressed === 'F10' && !shift)) return undefined;
      return item ? { kind: 'actions', key: item.key } : { kind: 'none' };
    default:
      return undefined;
  }
}
