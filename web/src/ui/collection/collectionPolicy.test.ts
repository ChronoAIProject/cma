import { describe, expect, it } from 'vitest';
import { collectionModel, initialKey, keyIntent, reconcileKey } from './collectionPolicy';
import { collectionItemId } from './collectionBindings';
import type { CollectionItem } from './types';

const model = (items: readonly CollectionItem<string>[]) => collectionModel(items, true);
const rows = model([
  { key: 'parent', expanded: true },
  { key: 'child', parent: 'parent' },
  { key: 'disabled', disabled: true },
  { key: 'last', expanded: false },
]);

describe('collection identity and order', () => {
  it('uses a valid initial selection and retains browsing identity across reorder', () => {
    const reordered = model([...rows.items].reverse());
    expect(initialKey(rows, 'child')).toBe('child');
    expect(initialKey(rows, 'missing')).toBe('parent');
    expect(initialKey(model([]))).toBeUndefined();
    expect(reconcileKey(rows, reordered, 'child')).toBe('child');
  });

  it('prefers a collapsed ancestor, then next or previous survivors in the prior order', () => {
    expect(
      reconcileKey(rows, model([{ key: 'parent', expanded: false }, { key: 'last' }]), 'child'),
    ).toBe('parent');
    expect(reconcileKey(rows, model([{ key: 'last' }, { key: 'disabled' }]), 'child')).toBe(
      'disabled',
    );
    expect(reconcileKey(rows, model([{ key: 'parent' }]), 'child')).toBe('parent');
    expect(reconcileKey(rows, model([{ key: 'new' }]), 'child')).toBe('new');
    expect(reconcileKey(rows, model([]), 'child')).toBeUndefined();
    expect(reconcileKey(model([]), rows, undefined)).toBe('parent');
  });

  it.each([
    [{ key: 'same' }, { key: 'same' }],
    [{ key: 'orphan', parent: 'missing' }],
    [
      { key: 'cycle', parent: 'link' },
      { key: 'link', parent: 'cycle' },
    ],
  ])(
    'rejects malformed collections in development and discards the affected branches',
    (...items) => {
      const input = [{ key: 'valid' }, ...items];
      expect(() => collectionModel(input, true)).toThrow();
      expect(collectionModel(input, false).items).toEqual([{ key: 'valid' }]);
    },
  );

  it('encodes distinct keys and keeps their IDs independent of order', () => {
    const ids = ['x y', 'x-y', 'x_20_y', '🧪', 'x:y', ''].map((key) =>
      collectionItemId('test', key),
    );
    expect(new Set(ids).size).toBe(6);
    expect(ids.every((id) => !/\s/.test(id))).toBe(true);
  });
});

describe('keyboard intent', () => {
  const intent = (
    key: string | undefined,
    pressed: string,
    mode: 'tree' | 'listbox' | 'input' = 'tree',
    shift = false,
  ) => keyIntent(rows, key, pressed, mode, shift);

  it('navigates between visible branches without wrapping the tree', () => {
    expect(intent('parent', 'ArrowUp')).toEqual({ kind: 'move', keys: [] });
    expect(intent('last', 'ArrowDown')).toEqual({ kind: 'move', keys: [] });
    expect(intent('parent', 'ArrowRight')).toEqual({ kind: 'move', keys: ['child'] });
    expect(intent('last', 'ArrowRight')).toEqual({ kind: 'expand', key: 'last', expanded: true });
    expect(intent('parent', 'ArrowLeft')).toEqual({
      kind: 'expand',
      key: 'parent',
      expanded: false,
    });
    expect(intent('child', 'ArrowLeft')).toEqual({ kind: 'move', keys: ['parent'] });
    expect(intent('last', 'ArrowLeft')).toEqual({ kind: 'none' });
    expect(intent('last', 'Home')).toMatchObject({ keys: ['parent', 'child', 'disabled', 'last'] });
    expect(intent('parent', 'End')).toMatchObject({
      keys: ['last', 'disabled', 'child', 'parent'],
    });
  });

  it('wraps result arrows and leaves text editing keys untouched', () => {
    expect(intent('last', 'ArrowDown', 'input')).toMatchObject({
      keys: ['parent', 'child', 'disabled', 'last'],
    });
    expect(intent('parent', 'ArrowUp', 'input')).toMatchObject({
      keys: ['last', 'disabled', 'child', 'parent'],
    });
    for (const key of ['Home', 'End', 'ArrowLeft', 'ArrowRight', ' ', 'x']) {
      expect(intent('parent', key, 'input')).toBeUndefined();
    }
  });

  it('restricts activation and row actions to the appropriate keys and items', () => {
    expect(intent('disabled', 'Enter')).toEqual({ kind: 'none' });
    expect(intent(undefined, 'Enter', 'input')).toEqual({ kind: 'none' });
    expect(intent('child', 'Enter', 'listbox')).toEqual({ kind: 'activate', key: 'child' });
    expect(intent('child', ' ')).toEqual({ kind: 'activate', key: 'child' });
    expect(intent('child', 'ContextMenu')).toEqual({ kind: 'actions', key: 'child' });
    expect(intent('child', 'F10', 'tree', true)).toEqual({ kind: 'actions', key: 'child' });
    expect(intent('child', 'F10')).toBeUndefined();
    expect(intent('child', 'ContextMenu', 'listbox')).toBeUndefined();
    expect(intent(undefined, 'ContextMenu')).toEqual({ kind: 'none' });
  });
});
