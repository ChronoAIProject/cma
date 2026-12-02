import { lazy, Suspense, type ComponentProps } from 'react';
import type { Tree, TreeCollection } from '../ui/Tree';
import { useTreeCollection } from '../ui/treeCollectionContext';
import { NavigationTree } from './NavigationTree';

export const experimentalNavigationTree =
  import.meta.env.MODE === 'tree-spike' || import.meta.env.MODE === 'navigation-tree-spike';

const ExperimentalTree = experimentalNavigationTree
  ? lazy(async () => ({ default: (await import('../ui/Tree')).Tree }))
  : undefined;

export function ShellTree(props: ComponentProps<typeof Tree>) {
  if (ExperimentalTree)
    return (
      <Suspense>
        <ExperimentalTree {...props} />
      </Suspense>
    );
  return (
    <NavigationTree aria-label={props['aria-label']} className={props.className}>
      {props.children}
    </NavigationTree>
  );
}

export function ShellTreeGroup({ label, children }: ComponentProps<TreeCollection['TreeGroup']>) {
  const Group = useTreeCollection()?.TreeGroup;
  return Group ? (
    <Group label={label}>{children}</Group>
  ) : (
    <div role="group" aria-label={label}>
      <p className="task-group__heading" aria-hidden="true">
        {label}
      </p>
      {children}
    </div>
  );
}
