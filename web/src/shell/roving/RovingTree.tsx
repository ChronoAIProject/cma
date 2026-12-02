import { createContext, useContext, useId, useRef, useState } from 'react';
import type { ReactNode, RefObject } from 'react';
import { useRovingCollection } from '../../ui/collection/useRovingCollection';
import type { CollectionItem, DomCollectionBinding } from '../../ui/collection/types';
import type { AppRoute } from '../../routing/routes';

interface RowActions {
  readonly collection: DomCollectionBinding<string>;
  readonly openActionKey?: string;
  changeActions(key: string, open: boolean, menuId: string): void;
}

const RovingRows = createContext<RowActions | null>(null);
export const useRovingTreeRow = () => useContext(RovingRows);

export function selectedTreeKey(route: AppRoute): string | undefined {
  switch (route.kind) {
    case 'agent':
      return `agent:${route.agentId}`;
    case 'workspace':
      return `workspace:${route.workspaceId}`;
    case 'sandbox':
      return `sandbox:${route.sandboxId}`;
    default:
      return undefined;
  }
}

export function RovingTree({
  label,
  className,
  items,
  selectedKey,
  active = true,
  emptyTabStop,
  fallbackRef,
  onToggle,
  recoverMissingItem,
  children,
}: {
  readonly label: string;
  readonly className?: string;
  readonly items: readonly CollectionItem<string>[];
  readonly selectedKey?: string;
  readonly active?: boolean;
  readonly emptyTabStop?: boolean;
  readonly fallbackRef?: RefObject<HTMLElement | null>;
  readonly onToggle?: (key: string) => void;
  readonly recoverMissingItem?: (key: string) => boolean;
  readonly children: ReactNode;
}) {
  const id = useId();
  const rootRef = useRef<HTMLDivElement>(null);
  const [openActionKey, setOpenActionKey] = useState<string>();
  if (openActionKey !== undefined && (!active || !items.some(({ key }) => key === openActionKey))) {
    setOpenActionKey(undefined);
  }
  const collection = useRovingCollection({
    id,
    rootRef,
    items,
    selectedKey,
    active,
    emptyTabStop,
    focusMode: 'roving',
    role: 'tree',
    fallbackRef: fallbackRef ?? rootRef,
    onActivate: (key) =>
      collection.itemElement(key)?.querySelector<HTMLElement>('.tree-row__label')?.click(),
    onExpandedChange: onToggle,
    recoverMissingItem,
    onOpenActions: (key) => {
      if (collection.itemElement(key)?.querySelector('.tree-row__menu')) setOpenActionKey(key);
    },
  });
  function changeActions(key: string, open: boolean, menuId: string) {
    if (open) {
      if (active && collection.itemElement(key)) setOpenActionKey(key);
      return;
    }
    setOpenActionKey((current) => (current === key ? undefined : current));
    const row = collection.itemElement(key);
    if (!row) return;
    const document = row.ownerDocument;
    const focus = document.activeElement;
    // Return before Menu's close effect runs. A pointer dismissal that has
    // already moved focus elsewhere leaves that target in place.
    if (
      focus === document.body ||
      row.contains(focus) ||
      document.getElementById(menuId)?.contains(focus)
    ) {
      collection.focusItem(key);
    }
  }
  return (
    <div {...collection.rootProps} ref={rootRef} className={className} aria-label={label}>
      <RovingRows.Provider value={{ collection, openActionKey, changeActions }}>
        {children}
      </RovingRows.Provider>
    </div>
  );
}
