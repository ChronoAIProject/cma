import type { AgentTaskStatus } from '@cma/client';
import {
  sandboxStatusPresentation,
  type SandboxStatusObservation,
} from '../vocabulary/sandboxStatus';
import { statusLabel } from '../vocabulary/status';
import { isLifecycleActionStatus, taskWords } from './taskStatus';

export type NavigationView = 'agent' | 'sandbox';
const sandboxFilters = [
  'active',
  'provisioning',
  'pausing',
  'paused',
  'reviving',
  'rotating',
  'failed',
] as const;

const inventoryTaskStatuses = {
  not_started: true,
  completed: true,
  working: true,
  waiting_approval: true,
  starting: true,
  paused: true,
  stopped: true,
  failed: true,
  unknown: true,
} satisfies Record<AgentTaskStatus, true>;

export function isInventoryTaskStatus(value: string): value is AgentTaskStatus {
  return Object.hasOwn(inventoryTaskStatuses, value);
}

export const navigationStatuses = (view: NavigationView, scoped = false) => [
  { value: 'all', label: 'All statuses' },
  ...(view === 'agent'
    ? Object.entries(taskWords)
        .filter(
          ([value]) => !scoped || isInventoryTaskStatus(value) || isLifecycleActionStatus(value),
        )
        .map(([value, label]) => ({ value, label }))
    : sandboxFilters.map((value) => ({ value, label: statusLabel(value) }))),
];

function sandboxNavigationGroups(status: string) {
  const selected = navigationStatuses('sandbox').find((option) => option.value === status);
  return selected && selected.value !== 'all'
    ? [{ id: status, label: selected.label }]
    : [
        { id: 'needs_attention', label: 'Needs attention' },
        { id: 'active', label: 'Active' },
        { id: 'idle', label: 'Idle · No tasks' },
        { id: 'paused', label: 'Paused' },
      ];
}

/** Group an already authorized inventory page without changing its pagination. */
export function sandboxNavigation<T>(
  items: readonly T[],
  sandboxOf: (item: T) => SandboxStatusObservation & { readonly id: string },
  filter: string,
  deletionRequested?: ReadonlySet<string>,
  childrenOf?: (item: T) => { readonly empty: boolean; readonly failed: boolean },
) {
  const groups = sandboxNavigationGroups(filter).map((group) => ({
    ...group,
    items: [] as T[],
  }));
  const byId = new Map(groups.map((group) => [group.id, group]));
  const visible: T[] = [];
  const deleting: T[] = [];
  for (const item of items) {
    const sandbox = sandboxOf(item);
    const { group, status } = sandboxStatusPresentation(
      sandbox,
      deletionRequested?.has(sandbox.id),
    );
    if (group === 'deleting') {
      deleting.push(item);
      continue;
    }
    const children = childrenOf?.(item);
    const attention = group === 'needs_attention' || children?.failed === true;
    if (
      group === 'hidden' ||
      (filter !== 'all' && (attention ? filter !== 'failed' : status !== filter))
    )
      continue;
    const destination = attention
      ? 'needs_attention'
      : group === 'paused'
        ? 'paused'
        : status === 'active' && children?.empty
          ? 'idle'
          : 'active';
    byId.get(filter === 'all' ? destination : filter)?.items.push(item);
    visible.push(item);
  }
  return { groups: groups.filter(({ items }) => items.length > 0), visible, deleting };
}

export function sandboxFilterEmpty(status: string, onPage = false) {
  const label = navigationStatuses('sandbox').find((option) => option.value === status)?.label;
  return `No Sandboxes match ${label ?? 'this status'}${onPage ? ' on this page' : ''}.`;
}

export function environmentGroupKey(id: string, filter: string): string {
  return filter === 'all' ? `group:${id}` : `filter:${id}`;
}

export function environmentGroupExpanded(id: string, filter: string): boolean {
  return filter !== 'all' || (id !== 'idle' && id !== 'paused');
}

export function groupEnvironmentDirectories(
  workspaces: readonly { readonly path?: string }[],
): boolean {
  if (workspaces.length <= 1) return false;
  return (
    workspaces.some(({ path }) => path === undefined) ||
    workspaces.filter(({ path }) => path !== '/home/cma/workspace').length >= 2
  );
}
