import { useCallback, useLayoutEffect, useRef, type RefCallback, type RefObject } from 'react';
import { canRecoverFocusWithin, focusable, isFocusAvailable } from '../plate';
import { recoveryOrder } from './recoveryPolicy';

export interface FocusRecoveryOptions<K extends string> {
  readonly rootRef: RefObject<HTMLElement | null>;
  readonly keys: readonly K[];
  readonly fallbackRef: RefObject<HTMLElement | null>;
  readonly active?: boolean;
}

export interface FocusRecovery<K extends string> {
  readonly itemRef: (key: K) => RefCallback<HTMLElement>;
}

interface FocusOwner<K> {
  readonly key: K;
  readonly element: HTMLElement;
  readonly order: readonly K[];
}

export function useFocusRecovery<K extends string>({
  rootRef,
  keys,
  fallbackRef,
  active = true,
}: FocusRecoveryOptions<K>): FocusRecovery<K> {
  const items = useRef(new Map<K, HTMLElement>());
  const owner = useRef<FocusOwner<K> | undefined>(undefined);
  const committedKeys = useRef(keys);
  const recover = useRef<() => void>(() => {});
  const itemRef = useCallback(
    (key: K): RefCallback<HTMLElement> =>
      (element) => {
        if (element) items.current.set(key, element);
        else items.current.delete(key);
      },
    [],
  );

  useLayoutEffect(() => {
    committedKeys.current = keys;
    recover.current = () => {
      const root = rootRef.current;
      const previous = owner.current;
      if (!active || !root || !previous) return;
      const document = root.ownerDocument;
      const focused = document.activeElement;
      const currentItem = items.current.get(previous.key);

      if (
        focused === previous.element &&
        keys.includes(previous.key) &&
        currentItem?.contains(focused) &&
        isFocusAvailable(previous.element)
      ) {
        owner.current = { ...previous, order: keys };
        return;
      }

      owner.current = undefined;
      if (
        !canRecoverFocusWithin(root) ||
        (focused &&
          focused !== document.body &&
          focused !== document.documentElement &&
          focused !== previous.element)
      )
        return;

      for (const key of recoveryOrder(previous.key, previous.order, keys)) {
        const item = items.current.get(key);
        if (!item || !root.contains(item)) continue;
        const target = focusable(item).find(
          (element) => !element.closest('[aria-disabled="true"]'),
        );
        if (target) {
          target.focus();
          if (document.activeElement === target) return;
        }
      }

      const fallback = fallbackRef.current;
      if (fallback && root.contains(fallback) && isFocusAvailable(fallback)) {
        fallback.focus();
        if (document.activeElement === fallback) return;
      }
      if (import.meta.env.DEV)
        throw new Error('Focus recovery requires a connected, focusable fallback within its root.');
      root.focus();
    };
    recover.current();
  });

  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!active || !root) return;
    const document = root.ownerDocument;
    const track = (target: EventTarget | null) => {
      if (
        !(target instanceof HTMLElement) ||
        target === document.body ||
        target === document.documentElement
      )
        return;
      owner.current = undefined;
      if (!root.contains(target)) return;
      for (const [key, item] of items.current) {
        if (committedKeys.current.includes(key) && item.contains(target)) {
          owner.current = { key, element: target, order: committedKeys.current };
          return;
        }
      }
    };
    track(document.activeElement);
    const onFocusIn = (event: FocusEvent) => track(event.target);
    document.addEventListener('focusin', onFocusIn);
    const observer = new MutationObserver(() => recover.current());
    observer.observe(root, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['disabled', 'hidden', 'inert', 'style', 'class', 'open', 'tabindex'],
    });
    return () => {
      observer.disconnect();
      document.removeEventListener('focusin', onFocusIn);
      owner.current = undefined;
    };
  }, [active, rootRef]);

  return { itemRef };
}
