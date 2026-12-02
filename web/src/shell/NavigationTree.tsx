import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import {
  useCallback,
  useLayoutEffect,
  useRef,
  type ComponentPropsWithoutRef,
  type FocusEvent,
} from 'react';
import { TreeNavigationContext } from './treeNavigationContext';
import { keyboardNavigation, visibleRows } from './treePresentation';

export function NavigationTree(props: ComponentPropsWithoutRef<'div'>) {
  const ref = useRef<HTMLDivElement>(null);
  const current = useRef<HTMLElement>(null);
  const hasFocus = useRef(false);

  const sync = useCallback((tree: HTMLDivElement, focused?: HTMLElement) => {
    const rows = visibleRows(tree);
    const previous = current.current;
    const remembered = rows.find((row) => row.dataset.nodeId === previous?.dataset.nodeId);
    const selected = rows.find((row) => row.getAttribute('aria-selected') === 'true');
    const parent = rows.find((row) => row.dataset.nodeId === previous?.dataset.parentId);
    const next = focused ?? remembered ?? parent ?? selected ?? rows[0];
    for (const row of tree.querySelectorAll<HTMLElement>('[role="treeitem"]')) {
      const tabIndex = row === next ? 0 : -1;
      if (row.closest('[role="tree"]') === tree && row.tabIndex !== tabIndex)
        row.tabIndex = tabIndex;
    }
    current.current = next ?? null;
    if (
      hasFocus.current &&
      previous &&
      !rows.includes(previous) &&
      document.activeElement === document.body &&
      !tree.closest('[hidden], [inert], details:not([open])')
    ) {
      focusWhenUnclaimed(next);
    }
  }, []);

  useLayoutEffect(() => {
    const tree = ref.current;
    if (!tree) return;
    sync(tree);
    // A row can move between groups or disappear without the tree itself rerendering.
    const observer = new MutationObserver(() => sync(tree));
    observer.observe(tree, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['aria-selected', 'hidden', 'open'],
    });
    return () => observer.disconnect();
  }, [sync]);

  function onFocus(event: FocusEvent<HTMLDivElement>) {
    const tree = event.currentTarget;
    const row = event.target.closest<HTMLElement>('[role="treeitem"]');
    if (!row || row.closest('[role="tree"]') !== tree) return;
    hasFocus.current = true;
    sync(tree, row);
  }

  return (
    <TreeNavigationContext value={true}>
      <div
        {...props}
        ref={ref}
        role="tree"
        onKeyDown={keyboardNavigation}
        onFocusCapture={onFocus}
        onBlurCapture={(event) => {
          if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) {
            hasFocus.current = false;
          }
        }}
      />
    </TreeNavigationContext>
  );
}
