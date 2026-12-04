import { cloneElement, Fragment, isValidElement, useContext, useLayoutEffect, useRef } from 'react';
import type { ComponentPropsWithRef, ReactNode, Ref } from 'react';
import { Button as AriaButton } from 'react-aria-components/Button';
import {
  CollectionRendererContext,
  type CollectionRenderer,
} from 'react-aria-components/CollectionBuilder';
import {
  Tree as AriaTree,
  TreeItem as AriaTreeItem,
  TreeItemContent,
  TreeSection,
  TreeStateContext,
  type TreeRenderProps,
} from 'react-aria-components/Tree';
import { TreeCollectionContext } from './treeCollectionContext';
import { recoveryOrder } from './focus/recoveryPolicy';

const nestedRenderer: CollectionRenderer = {
  CollectionRoot({ collection }) {
    return [...collection]
      .filter((node) => node.parentKey == null)
      .map((node) => <Fragment key={node.key}>{node.render?.(node)}</Fragment>);
  },
  CollectionBranch({ collection, parent }) {
    return [...(collection.getChildren?.(parent.key) ?? [])]
      .filter((node) => node.type === 'item' && node.parentKey === parent.key)
      .map((node) => <Fragment key={node.key}>{node.render?.(node)}</Fragment>);
  },
};

export function Tree({
  'aria-busy': busy,
  children,
  expandedKeys,
  onExpandedChange,
  selectedKey,
  ...props
}: {
  readonly 'aria-label': string;
  readonly 'aria-busy'?: boolean;
  readonly className?: string;
  readonly children: ReactNode;
  readonly expandedKeys?: ReadonlySet<string>;
  readonly onExpandedChange?: (key: string) => void;
  readonly selectedKey?: string;
}) {
  return (
    <TreeCollectionContext value={treeCollection}>
      <CollectionRendererContext value={nestedRenderer}>
        <AriaTree
          {...props}
          className={props.className ?? ''}
          expandedKeys={expandedKeys}
          onExpandedChange={(keys) => {
            if (!expandedKeys || !onExpandedChange) return;
            for (const key of expandedKeys) {
              if (!keys.has(key)) onExpandedChange(key);
            }
            for (const key of keys) {
              if (typeof key === 'string' && !expandedKeys.has(key)) onExpandedChange(key);
            }
          }}
          selectionMode="single"
          // Navigation owns selection. Escape belongs to the enclosing drawer or menu.
          escapeKeyBehavior="none"
          selectedKeys={selectedKey === undefined ? [] : [selectedKey]}
          render={(tree, { state, isEmpty }) => (
            <TreeRoot
              dom={{ ...tree, 'aria-busy': busy }}
              state={state}
              isEmpty={isEmpty}
              selectedKey={selectedKey}
            />
          )}
        >
          {children}
        </AriaTree>
      </CollectionRendererContext>
    </TreeCollectionContext>
  );
}

function TreeRoot({
  dom,
  state,
  isEmpty,
  selectedKey,
}: {
  readonly dom: ComponentPropsWithRef<'div'>;
  readonly state: TreeRenderProps['state'];
  readonly isEmpty: boolean;
  readonly selectedKey?: string;
}) {
  const { collection, selectionManager } = state;
  const previousCollection = useRef(collection);
  useLayoutEffect(() => {
    const previous = previousCollection.current;
    previousCollection.current = collection;
    const focusedKey = selectionManager.focusedKey;
    if (focusedKey != null && previous === collection) return;
    const visible = visibleKeys(collection);
    if (focusedKey != null && visible.includes(focusedKey)) return;
    if (focusedKey == null && isEmpty) return;

    // The shell restores DOM focus after all of its trees commit a read.
    // Prevent a disappearing collection from focusing its own fallback first.
    if (focusedKey != null && selectionManager.isFocused) selectionManager.setFocused(false);

    // RAC's default removal fallback is adjacent. Navigation prefers the
    // nearest surviving ancestor, then the previous collection's reading order.
    if (focusedKey != null) {
      let ancestor = previous.getItem(focusedKey)?.parentKey;
      while (ancestor != null) {
        if (visible.includes(ancestor)) {
          selectionManager.setFocusedKey(ancestor);
          return;
        }
        ancestor = previous.getItem(ancestor)?.parentKey;
      }
      const [adjacent] = recoveryOrder(focusedKey, visibleKeys(previous), visible);
      if (adjacent != null) {
        selectionManager.setFocusedKey(adjacent);
        return;
      }
    }
    selectionManager.setFocusedKey(
      selectedKey !== undefined && visible.includes(selectedKey)
        ? selectedKey
        : (visible[0] ?? null),
    );
  }, [collection, selectionManager, isEmpty, selectedKey]);

  return (
    <div
      {...dom}
      role="tree"
      tabIndex={isEmpty ? undefined : dom.tabIndex}
      onKeyDown={(event) => {
        // The focused row is already the tree's single tab stop. Moving focus
        // to the root before Shift+Tab confuses the enclosing drawer's trap.
        if (
          event.key === 'Tab' &&
          event.target instanceof HTMLElement &&
          event.target.matches('[role="treeitem"][tabindex="0"]')
        )
          return;
        dom.onKeyDown?.(event);
      }}
    />
  );
}

function visibleKeys(collection: TreeRenderProps['state']['collection']) {
  const keys = [];
  for (let key = collection.getFirstKey(); key != null; key = collection.getKeyAfter(key)) {
    if (collection.getItem(key)?.type === 'item') keys.push(key);
  }
  return keys;
}

export function TreeGroup({
  label,
  children,
}: {
  readonly label: string;
  readonly children: ReactNode;
}) {
  return (
    <TreeSection
      aria-label={label}
      className=""
      render={({ children, ...group }) => (
        <div {...group} role="group">
          <p className="task-group__heading" aria-hidden="true">
            {label}
          </p>
          {children}
        </div>
      )}
    >
      {children}
    </TreeSection>
  );
}

function TreeChildren({ nodeId }: { readonly nodeId: string }) {
  const state = useContext(TreeStateContext);
  const collection = state?.collection;
  const node = collection?.getItem(nodeId);
  if (!collection || !node) return null;
  const Branch = nestedRenderer.CollectionBranch;
  return <Branch collection={collection} parent={node} />;
}

function TreeItem({
  nodeId,
  label,
  controlsId,
  row,
  rowRef,
  branchNotice,
  children,
}: {
  readonly nodeId: string;
  readonly label: string;
  readonly controlsId?: string;
  readonly row: Omit<ComponentPropsWithRef<'div'>, 'ref'>;
  readonly rowRef: Ref<HTMLDivElement>;
  readonly branchNotice?: ReactNode;
  readonly children?: ReactNode;
}) {
  return (
    <AriaTreeItem
      id={nodeId}
      textValue={label}
      aria-label={row['aria-label']}
      hasChildItems={row['aria-expanded'] !== undefined}
      className={row.className}
      ref={rowRef}
      render={({ children: content, ...props }) => {
        const expanded = row['aria-expanded'] === true;
        // The TreeItem render slot retains RAC's event handlers and chevron context.
        // This navigation tree has one surface per item, so its cell is presentational.
        const labelContent = isValidElement<ComponentPropsWithRef<'div'>>(content)
          ? cloneElement(content, { role: undefined, 'aria-colindex': undefined })
          : content;
        const item = (
          <div
            {...row}
            {...props}
            role="treeitem"
            aria-label={row['aria-label']}
            aria-labelledby={row['aria-labelledby']}
            aria-description={row['aria-description']}
            aria-level={row['aria-level']}
            aria-expanded={row['aria-expanded']}
            aria-selected={row['aria-selected']}
            aria-disabled={row['aria-disabled']}
            aria-owns={expanded && controlsId ? `${controlsId}-group` : undefined}
            aria-keyshortcuts={row['aria-keyshortcuts']}
            onKeyDownCapture={(event) => {
              const target = event.currentTarget;
              if (event.target === target && event.key === 'ArrowRight' && expanded) {
                const child =
                  target.nextElementSibling?.querySelector<HTMLElement>('[role="treeitem"]');
                if (child) {
                  event.preventDefault();
                  event.stopPropagation();
                  child.focus();
                  return;
                }
              }
              props.onKeyDownCapture?.(event);
            }}
            onKeyDown={(event) => {
              row.onKeyDown?.(event);
              if (!event.defaultPrevented) props.onKeyDown?.(event);
            }}
            onFocus={(event) => {
              props.onFocus?.(event);
              row.onFocus?.(event);
            }}
            onBlur={(event) => {
              props.onBlur?.(event);
              row.onBlur?.(event);
            }}
          >
            {labelContent}
          </div>
        );
        return controlsId ? (
          <div className="resource-tree__branch">
            {item}
            <div id={controlsId} hidden={!expanded}>
              {expanded ? (
                <>
                  <div id={`${controlsId}-group`} role="group">
                    <TreeChildren nodeId={nodeId} />
                  </div>
                  {branchNotice}
                </>
              ) : null}
            </div>
          </div>
        ) : (
          item
        );
      }}
    >
      <TreeItemContent>{row.children}</TreeItemContent>
      {children}
    </AriaTreeItem>
  );
}

function TreeDisclosure(
  props: Pick<
    ComponentPropsWithRef<'button'>,
    'className' | 'aria-label' | 'aria-expanded' | 'aria-controls' | 'children'
  >,
) {
  return (
    <AriaButton
      {...props}
      slot="chevron"
      excludeFromTabOrder
      render={(button) => <button {...button} aria-labelledby={undefined} />}
    />
  );
}

const treeCollection = { TreeItem, TreeDisclosure };
export type TreeCollection = typeof treeCollection;
