import type { ChannelFacts } from '../resources/useChannelFacts';
import { channelLabel } from '../resources/channelLabels';
import type { NavigationSandbox } from './navigation';
export function treeAgentIds(items: readonly NavigationSandbox[]): string[] {
  return items.flatMap(({ sandbox, workspaces }) =>
    sandbox.status === 'retired'
      ? []
      : workspaces
          .filter((workspace) => workspace.status !== 'removed')
          .flatMap((workspace) =>
            workspace.agents.filter((agent) => agent.status !== 'deleted').map((agent) => agent.id),
          ),
  );
}
export function ChannelBadge({ id, facts }: { readonly id: string; readonly facts: ChannelFacts }) {
  const value = facts.get(id);
  return value === undefined || !value.has_history ? null : (
    <span className="tree-row__origin" title={channelLabel(value)}>
      {value.active ? 'Channel linked' : 'Channel history'}
    </span>
  );
}
