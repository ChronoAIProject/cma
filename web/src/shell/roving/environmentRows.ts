import { sandboxChildrenReadable } from '../../sandbox/lifecycle';
import type { NavigationSandbox } from '../navigation';
import type { CollectionItem } from '../../ui/collection/types';

export function uniqueKeys<T>(values: readonly T[], key: (value: T) => string): T[] {
  const counts = new Map<string, number>();
  for (const value of values) {
    const identity = key(value);
    counts.set(identity, (counts.get(identity) ?? 0) + 1);
  }
  return values.filter((value) => counts.get(key(value)) === 1);
}

export function environmentRows(
  items: readonly NavigationSandbox[],
  collapsed: ReadonlySet<string>,
) {
  const collectionItems: CollectionItem<string>[] = [];
  const workspaces = new Set(
    uniqueKeys(
      items.flatMap((item) =>
        item.workspaces.filter((workspace) => workspace.status !== 'removed'),
      ),
      ({ id }) => id,
    ).map(({ id }) => id),
  );
  const agents = new Set(
    uniqueKeys(
      items.flatMap((item) =>
        item.workspaces.flatMap((workspace) =>
          workspace.agents.filter((agent) => agent.status !== 'deleted'),
        ),
      ),
      ({ id }) => id,
    ).map(({ id }) => id),
  );
  const groupItems = uniqueKeys(items, ({ sandbox }) => sandbox.id).map(
    ({ sandbox, workspaces: all }) => {
      const key = `sandbox:${sandbox.id}`;
      const expanded = sandboxChildrenReadable(sandbox) ? !collapsed.has(key) : undefined;
      collectionItems.push({ key, expanded });
      return {
        sandbox,
        workspaces: all
          .filter((workspace) => workspaces.has(workspace.id))
          .map((workspace) => {
            const workspaceKey = `workspace:${workspace.id}`;
            const workspaceExpanded =
              workspace.status === 'ready' ? !collapsed.has(workspaceKey) : undefined;
            const allowedAgents = workspace.agents.filter((agent) => agents.has(agent.id));
            if (expanded) {
              collectionItems.push({ key: workspaceKey, parent: key, expanded: workspaceExpanded });
              if (workspaceExpanded) {
                for (const agent of allowedAgents)
                  collectionItems.push({ key: `agent:${agent.id}`, parent: workspaceKey });
              }
            }
            return { ...workspace, agents: allowedAgents };
          }),
      };
    },
  );
  return { groupItems, collectionItems };
}
