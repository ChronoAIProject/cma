import { useCallback, useLayoutEffect, useRef, type RefCallback, type RefObject } from 'react';
import { canRecoverFocusWithin, focusable, isFocusAvailable, recoverFocus } from '../plate';
import { recoveryOrder } from './recoveryPolicy';

export interface FocusRecoveryOptions<K> {
  readonly rootRef: RefObject<HTMLElement | null>;
  readonly keys: readonly K[];
  readonly fallbackRef?: RefObject<HTMLElement | null>;
  readonly active?: boolean;
}

export interface FocusRecovery<K> {
  readonly itemRef: (key: K) => RefCallback<HTMLElement>;
  readonly focusFallback: (options?: FocusOptions) => boolean;
}

interface FocusOwner<K> {
  readonly key: K;
  readonly element: HTMLElement;
  readonly order: readonly K[];
}

export function useFocusRecovery<K>({
  rootRef,
  keys,
  fallbackRef,
  active = true,
}: FocusRecoveryOptions<K>): FocusRecovery<K> {
  const items = useRef(new Map<K, HTMLElement>());
  const owner = useRef<FocusOwner<K> | undefined>(undefined);
  const committedKeys = useRef(keys);
  const binding = useRef<{ readonly root: HTMLElement; readonly dispose: () => void } | undefined>(
    undefined,
  );
  const recover = useRef<() => void>(() => {});
  const itemRef = useCallback(
    (key: K): RefCallback<HTMLElement> =>
      (element) => {
        if (element) items.current.set(key, element);
        else items.current.delete(key);
      },
    [],
  );

  const releaseBinding = useCallback(() => {
    binding.current?.dispose();
    binding.current = undefined;
    owner.current = undefined;
  }, []);

  function focusFallback(options?: FocusOptions) {
    const fallback = fallbackRef?.current;
    if (!active || !fallback || !rootRef.current?.contains(fallback)) return false;
    return recoverFocus(fallback, options);
  }

  useLayoutEffect(() => {
    committedKeys.current = keys;
    const track = (root: HTMLElement, target: EventTarget | null) => {
      if (
        !(target instanceof HTMLElement) ||
        target === root.ownerDocument.body ||
        target === root.ownerDocument.documentElement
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
    recover.current = () => {
      const root = binding.current?.root;
      const previous = owner.current;
      if (!root || root !== rootRef.current || !previous) return;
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

      if (
        !canRecoverFocusWithin(root) ||
        (focused &&
          focused !== document.body &&
          focused !== document.documentElement &&
          focused !== previous.element)
      ) {
        owner.current = undefined;
        return;
      }

      for (const key of recoveryOrder(previous.key, previous.order, keys)) {
        const item = items.current.get(key);
        if (!item || !root.contains(item)) continue;
        const target = focusable(item).find(
          (element) => !element.closest('[aria-disabled="true"]'),
        );
        if (target) {
          owner.current = undefined;
          target.focus();
          if (document.activeElement === target) return;
        }
      }

      if (!fallbackRef && keys.includes(previous.key)) return;
      owner.current = undefined;
      if (!fallbackRef) return;
      if (focusFallback()) return;
      if (import.meta.env.DEV)
        throw new Error('Focus recovery requires a connected, focusable fallback within its root.');
      root.focus();
    };
    const root = active ? rootRef.current : null;
    if (root && binding.current?.root === root) {
      // A newly mounted input can autofocus before its row has committed.
      if (!owner.current) track(root, root.ownerDocument.activeElement);
      recover.current();
      return;
    }
    // The ref object survives DOM replacement. Only the same root may keep its focus owner.
    releaseBinding();
    if (!root) return;
    const document = root.ownerDocument;
    track(root, document.activeElement);
    const onFocusIn = (event: FocusEvent) => track(root, event.target);
    document.addEventListener('focusin', onFocusIn);
    const observer = new MutationObserver(() => recover.current());
    observer.observe(root, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['disabled', 'hidden', 'inert', 'style', 'class', 'open', 'tabindex'],
    });
    binding.current = {
      root,
      dispose: () => {
        observer.disconnect();
        document.removeEventListener('focusin', onFocusIn);
      },
    };
  });

  useLayoutEffect(() => releaseBinding, [releaseBinding]);

  return { itemRef, focusFallback };
}
