import { type ComponentPropsWithRef, type ReactNode, type Ref } from 'react';
import {
  Tree as AriaTree,
  TreeItem as AriaTreeItem,
  TreeItemContent,
  TreeSection,
  TreeHeader,
} from 'react-aria-components/Tree';
import { Button as AriaButton } from 'react-aria-components/Button';
import {
  NavigationTree,
  NavigationTreeItem,
  NavigationTreeItemContent,
} from 'react-aria-components/NavigationTree';

import { TreeCollectionContext } from './treeCollectionContext';

const navigation = import.meta.env.MODE === 'navigation-tree-spike';
const Item = navigation ? NavigationTreeItem : AriaTreeItem;
const Content = navigation ? NavigationTreeItemContent : TreeItemContent;

export function Tree({
  children,
  expandedKeys,
  onExpandedChange,
  selectedKey,
  selectedRoute,
  ...props
}: {
  readonly 'aria-label': string;
  readonly className?: string;
  readonly children: ReactNode;
  readonly expandedKeys?: ReadonlySet<string>;
  readonly onExpandedChange?: (key: string) => void;
  readonly selectedKey?: string;
  readonly selectedRoute?: string;
}) {
  const common = {
    ...props,
    expandedKeys,
    onExpandedChange(keys: Set<string | number | bigint>) {
      if (!expandedKeys || !onExpandedChange) return;
      for (const key of expandedKeys) {
        if (!keys.has(key)) onExpandedChange(key);
      }
      for (const key of keys) {
        if (typeof key === 'string' && !expandedKeys.has(key)) onExpandedChange(key);
      }
    },
  };
  return (
    <TreeCollectionContext value={treeCollection}>
      {navigation ? (
        <NavigationTree {...common} selectedRoute={selectedRoute}>
          {children}
        </NavigationTree>
      ) : (
        <AriaTree
          {...common}
          selectionMode="single"
          selectedKeys={selectedKey === undefined ? [] : [selectedKey]}
        >
          {children}
        </AriaTree>
      )}
    </TreeCollectionContext>
  );
}

function TreeGroup({ label, children }: { readonly label: string; readonly children: ReactNode }) {
  return (
    <TreeSection aria-label={label}>
      <TreeHeader className="task-group__heading">{label}</TreeHeader>
      {children}
    </TreeSection>
  );
}

function TreeItem({
  nodeId,
  label,
  href,
  expandable,
  row,
  rowRef,
  children,
}: {
  readonly nodeId: string;
  readonly label: string;
  readonly href?: string;
  readonly expandable: boolean;
  readonly row: Omit<ComponentPropsWithRef<'div'>, 'ref'>;
  readonly rowRef: Ref<HTMLDivElement>;
  readonly children?: ReactNode;
}) {
  return (
    <Item
      id={nodeId}
      href={navigation ? href : undefined}
      textValue={label}
      aria-label={row['aria-label']}
      hasChildItems={expandable}
      className={row.className}
      ref={rowRef}
      render={(props) => (
        <div
          {...row}
          {...props}
          aria-selected={row['aria-selected']}
          aria-keyshortcuts={row['aria-keyshortcuts']}
          onKeyDownCapture={(event) => {
            const target = event.currentTarget;
            if (
              event.target === target &&
              event.key === 'ArrowRight' &&
              target.getAttribute('aria-expanded') === 'true'
            ) {
              // Match the shell's parent-to-child movement without replacing RAC expansion.
              const tree = target.closest('[role="treegrid"]');
              const child = tree?.querySelector<HTMLElement>(
                `[data-parent-id="${CSS.escape(nodeId)}"]`,
              );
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
        />
      )}
    >
      <Content>{row.children}</Content>
      {children}
    </Item>
  );
}

function TreeDisclosure(
  props: Pick<
    ComponentPropsWithRef<'button'>,
    'className' | 'aria-label' | 'aria-expanded' | 'children'
  >,
) {
  return <AriaButton {...props} aria-labelledby={undefined} slot="chevron" excludeFromTabOrder />;
}

const treeCollection = { TreeGroup, TreeItem, TreeDisclosure };
export type TreeCollection = typeof treeCollection;
