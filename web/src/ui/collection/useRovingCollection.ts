import { useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import { canRecoverFocusWithin, isFocusAvailable } from '../plate';
import { collectionItemId, collectionKey } from './collectionBindings';
import { collectionModel, initialKey, keyIntent, reconcileKey } from './collectionPolicy';
import type {
  CollectionBinding,
  DomCollectionBinding,
  DomCollectionOptions,
  InputCollectionBinding,
  InputCollectionOptions,
} from './types';

export function useRovingCollection<K extends string>(
  options: DomCollectionOptions<K>,
): DomCollectionBinding<K>;
export function useRovingCollection<K extends string>(
  options: InputCollectionOptions<K>,
): InputCollectionBinding<K>;
export function useRovingCollection<K extends string>(
  options: DomCollectionOptions<K> | InputCollectionOptions<K>,
): DomCollectionBinding<K> | InputCollectionBinding<K> {
  const { rootRef, items, selectedKey, active = true, id, role } = options;
  const prefix = useId();
  const model = useMemo(() => collectionModel(items, import.meta.env.DEV), [items]);
  const query = options.focusMode === 'activedescendant' ? options.queryKey : undefined;
  const [cursor, setCursor] = useState(() => ({
    model,
    query,
    key: initialKey(model, selectedKey),
  }));
  let activeKey = cursor.key;
  if (cursor.model !== model || cursor.query !== query) {
    activeKey =
      cursor.query !== query
        ? initialKey(model)
        : cursor.model.items.length === 0
          ? initialKey(model, selectedKey)
          : reconcileKey(cursor.model, model, cursor.key);
    setCursor({ model, query, key: activeKey });
  }

  const rows = useRef(new Map<K, HTMLElement>());
  const owner = useRef<{ key: K | undefined; element: HTMLElement } | undefined>(undefined);
  const input = options.focusMode === 'activedescendant';
  const inputRef = input ? options.inputRef : undefined;
  const fallbackRef = input ? undefined : options.fallbackRef;
  const select = (key: K) => {
    if (model.byKey.has(key))
      setCursor((current) => (current.key === key ? current : { ...current, key }));
  };

  function focusItem(key: K) {
    const root = rootRef.current;
    const element = rows.current.get(key);
    if (!active || !root || !element || !canRecoverFocusWithin(root) || !isFocusAvailable(element))
      return false;
    element.focus();
    return element.ownerDocument.activeElement === element;
  }

  useLayoutEffect(() => {
    if (input || !active) {
      owner.current = undefined;
      return;
    }
    const root = rootRef.current;
    if (!root) return;
    const document = root.ownerDocument;
    const leave = (event: FocusEvent) => {
      const target = event.target;
      // React also delivers a portalled menu's focus event to its owning row.
      if (
        target instanceof HTMLElement &&
        !root.contains(target) &&
        owner.current?.element !== target
      ) {
        owner.current = undefined;
      }
    };
    document.addEventListener('focusin', leave);
    return () => document.removeEventListener('focusin', leave);
  }, [active, input, rootRef]);

  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!active || !root) return;
    const document = root.ownerDocument;
    const focused = document.activeElement;
    if (inputRef) {
      if (activeKey !== undefined && focused === inputRef.current) {
        rows.current.get(activeKey)?.scrollIntoView?.({ block: 'nearest' });
      }
      return;
    }
    const previous = owner.current;
    if (!previous) return;
    if (previous.key === undefined && focused === root) {
      if (activeKey !== undefined && canRecoverFocusWithin(root)) {
        const target = rows.current.get(activeKey);
        if (target && isFocusAvailable(target)) target.focus();
      }
      return;
    }
    if (
      previous.key !== undefined &&
      model.byKey.has(previous.key) &&
      focused === previous.element &&
      isFocusAvailable(previous.element)
    )
      return;

    owner.current = undefined;
    if (!canRecoverFocusWithin(root) || (focused !== document.body && focused !== previous.element))
      return;
    if (
      previous.key !== undefined &&
      !model.byKey.has(previous.key) &&
      options.focusMode === 'roving' &&
      options.recoverMissingItem?.(previous.key)
    )
      return;
    const target = activeKey === undefined ? undefined : rows.current.get(activeKey);
    if (target && isFocusAvailable(target)) {
      target.focus();
      if (document.activeElement === target) return;
    }
    const fallback = fallbackRef?.current;
    if (fallback && canRecoverFocusWithin(fallback)) fallback.focus();
  });

  function onKeyDown(event: KeyboardEvent, key: K | undefined) {
    const pressed = collectionKey(event, input);
    if (!active || pressed === undefined) return;
    const intent = keyIntent(model, key, pressed, input ? 'input' : role, event.shiftKey);
    if (!intent) return;
    event.preventDefault();
    if (intent.kind === 'move') {
      if (input) {
        if (intent.keys[0] !== undefined) select(intent.keys[0]);
      } else {
        intent.keys.some(focusItem);
      }
    } else if (intent.kind === 'activate') {
      if (!event.repeat) options.onActivate(intent.key);
    } else if (options.focusMode === 'roving') {
      if (intent.kind === 'expand') options.onExpandedChange?.(intent.key, intent.expanded);
      if (intent.kind === 'actions') options.onOpenActions?.(intent.key);
    }
  }

  const binding: CollectionBinding<K> = {
    activeKey,
    rootProps: {
      role,
      id,
      ...(input
        ? {}
        : {
            tabIndex: active && activeKey === undefined && options.emptyTabStop !== false ? 0 : -1,
            onFocus: (event) => {
              if (event.target === event.currentTarget)
                owner.current = { element: event.currentTarget, key: undefined };
            },
            onKeyDown: (event) => {
              const target = event.target;
              if (target === event.currentTarget) onKeyDown(event, activeKey);
              else if (activeKey !== undefined && target === rows.current.get(activeKey))
                onKeyDown(event, activeKey);
            },
          }),
    },
    itemProps(key) {
      const item = model.byKey.get(key);
      return {
        ref: (element) => {
          if (element && item) rows.current.set(key, element);
          else rows.current.delete(key);
        },
        id: collectionItemId(prefix, key),
        role: role === 'tree' ? 'treeitem' : 'option',
        'aria-selected':
          selectedKey === key || (input && selectedKey === undefined && key === activeKey),
        'aria-disabled': item === undefined || item.disabled || undefined,
        'aria-expanded': item?.expanded,
        ...(input
          ? {
              onPointerMove: () => {
                if (active) select(key);
              },
              onMouseDown: (event) => event.preventDefault(),
              onClick: () => {
                if (active && item && !item.disabled) options.onActivate(key);
              },
            }
          : {
              tabIndex: active && item && key === activeKey ? 0 : -1,
              onFocus: (event) => {
                if (!active || !item) return;
                owner.current = { key, element: event.target };
                select(key);
              },
            }),
      };
    },
  };
  if (!input) return { ...binding, focusItem, itemElement: (key) => rows.current.get(key) };
  return {
    ...binding,
    inputProps: {
      role: 'combobox',
      'aria-controls': id,
      'aria-expanded': active,
      'aria-autocomplete': 'list',
      'aria-activedescendant':
        active && activeKey !== undefined ? collectionItemId(prefix, activeKey) : undefined,
      onKeyDown: (event) => onKeyDown(event, activeKey),
      onFocus: () => {
        if (activeKey !== undefined)
          rows.current.get(activeKey)?.scrollIntoView?.({ block: 'nearest' });
      },
    },
  };
}
