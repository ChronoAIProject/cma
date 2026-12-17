import { focusTarget } from '../ui/focus';
import { useLayoutEffect, useRef, type FocusEvent, type RefObject } from 'react';
import { recoveryOrder } from '../ui/focus/recoveryPolicy';
import { canRecoverFocusWithin, isFocusAvailable } from '../ui/plate';

interface FocusedRow {
  readonly element: HTMLElement;
  readonly key: string;
  readonly ancestors: readonly string[];
  readonly order: readonly string[];
}

function visibleRows(root: HTMLElement) {
  return new Map(
    Array.from(root.querySelectorAll<HTMLElement>('[role="treeitem"][data-node-id]'))
      .filter(isFocusAvailable)
      .map((row) => [row.dataset.nodeId!, row]),
  );
}

function snapshot(rows: Map<string, HTMLElement>, key: string, element: HTMLElement): FocusedRow {
  const ancestors: string[] = [];
  let parent = rows.get(key)?.dataset.parentId;
  while (parent && rows.has(parent)) {
    ancestors.push(parent);
    parent = rows.get(parent)?.dataset.parentId;
  }
  return { element, key, ancestors, order: [...rows.keys()] };
}

export function useTreeFocus(
  active = true,
  fallbackRef?: RefObject<HTMLButtonElement | null>,
  waitingForRows = false,
) {
  const ref = useRef<HTMLDivElement>(null);
  const focused = useRef<FocusedRow | undefined>(undefined);
  useLayoutEffect(() => {
    const root = ref.current;
    if (!active || !root) {
      focused.current = undefined;
      return;
    }
    let fallbackFrame: number | undefined;
    const recover = (allowEmptyFallback = false) => {
      const previous = focused.current;
      if (!previous || waitingForRows || !canRecoverFocusWithin(root)) return;
      const document = root.ownerDocument;
      const current = document.activeElement;
      if (current === previous.element && isFocusAvailable(previous.element)) {
        focused.current = snapshot(visibleRows(root), previous.key, previous.element);
        return;
      }
      // RAC can briefly focus the collection root before its replacement row commits.
      if (
        current !== document.body &&
        !(current?.matches('[role="tree"]') && root.contains(current))
      )
        return;

      // The collection may remount a row under a new status group during a read.
      const rows = visibleRows(root);
      if (!rows.size && !allowEmptyFallback) {
        // The rows commit after the surrounding navigation becomes ready.
        fallbackFrame ??= requestAnimationFrame(() => {
          fallbackFrame = undefined;
          recover(true);
        });
        return;
      }
      const keys = [
        previous.key,
        ...previous.ancestors,
        ...recoveryOrder(previous.key, previous.order, [...rows.keys()]),
      ];
      const row = keys.map((key) => rows.get(key)).find((candidate) => candidate !== undefined);
      const fallback = fallbackRef?.current;
      const target =
        row ??
        rows.values().next().value ??
        (fallback && isFocusAvailable(fallback) ? fallback : undefined);
      if (target) {
        focused.current = undefined;
        focusTarget(target);
      }
    };
    // RAC commits its collection separately from the shell's status render.
    const observer = new MutationObserver(() => recover());
    observer.observe(root, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['hidden', 'open', 'inert'],
    });
    recover();
    return () => {
      observer.disconnect();
      if (fallbackFrame !== undefined) cancelAnimationFrame(fallbackFrame);
    };
  }, [active, fallbackRef, waitingForRows]);
  return {
    ref,
    onFocusCapture: (event: FocusEvent<HTMLDivElement>) => {
      if (!active) return;
      const row = event.target.closest<HTMLElement>('[role="treeitem"][data-node-id]');
      const key = row?.dataset.nodeId;
      if (!key && event.target.matches('[role="tree"]')) return;
      focused.current = key
        ? snapshot(visibleRows(event.currentTarget), key, event.target)
        : undefined;
    },
    onBlurCapture: (event: FocusEvent<HTMLDivElement>) => {
      if (
        event.relatedTarget &&
        event.relatedTarget !== event.currentTarget.ownerDocument.body &&
        !event.currentTarget.contains(event.relatedTarget)
      )
        focused.current = undefined;
    },
  };
}
