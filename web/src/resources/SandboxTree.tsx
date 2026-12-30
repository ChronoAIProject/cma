import { AsyncStatus } from '../ui/AsyncStatus';
import { useAccessSummaries, type AccessSummaries } from './useAccessSummaries';
import { useCallback, useId, useState } from 'react';
import { type AccessibleSandboxSummary } from '@cma/client';
import type { ResourceViewsClient } from './client';
import type { AppRoute } from '../routing/routes';
import { Button } from '../ui/Button';
import { useSandboxList } from '../data/resourceLists';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconRefreshOutline16,
} from '../ui/icons';
import { scopeValue } from './scope';
import { accessibleSandboxObservation, SandboxBranch, type TreeExpansion } from './HierarchyTree';
import { Tree } from '../ui/Tree';
import '../shell/Tree.css';
import {
  environmentGroupExpanded,
  environmentGroupKey,
  sandboxFilterEmpty,
  sandboxNavigation,
} from '../shell/navigationStatuses';
import { DeletionProgressList } from '../shell/DeletionProgressList';
import { useTreeFocus } from '../shell/useTreeFocus';
import { useTreeCollapse } from '../state/navigation';
import { useAuthenticatedSubject } from '../auth/identity';
import { sandboxCheckpointCaptureHeld } from '../sandbox/lifecycle';

interface Props {
  readonly client: ResourceViewsClient;
  readonly route?: AppRoute;
  readonly organization?: string;
  readonly statusFilter?: string;
  readonly shared?: boolean;
  readonly onNavigate: (route: AppRoute) => void;
}

export function SandboxTree(props: Props) {
  return <SandboxTreePage key={scopeValue(props.organization, props.shared)} {...props} />;
}

function SandboxTreePage({
  client,
  organization,
  shared,
  onNavigate,
  route = { kind: 'home' },
  statusFilter = 'all',
}: Props) {
  const viewer = useAuthenticatedSubject();
  const expansion = useTreeCollapse(viewer ?? 'anonymous');
  const [cursors, setCursors] = useState<readonly (string | undefined)[]>([undefined]);
  const cursor = cursors.at(-1);
  const current = useSandboxList(client, organization, shared, cursor);
  const focus = useTreeFocus();
  const items = current.state.status === 'ready' ? current.state.value.items : [];
  const { groups, deleting } = sandboxNavigation(
    items,
    accessibleSandboxObservation,
    statusFilter,
    undefined,
    (sandbox) => ({
      empty:
        sandbox.access !== 'shared' &&
        sandbox.agent_count === 0 &&
        sandbox.workspace_count === 0 &&
        accessibleSandboxObservation(sandbox).lifecycle !== undefined &&
        !sandboxCheckpointCaptureHeld(accessibleSandboxObservation(sandbox)),
      failed: false,
    }),
  );
  const accessSummaries = useAccessSummaries(
    client,
    'sandbox',
    current.state.status === 'ready' ? current.state.value.items.map((row) => row.id) : [],
    scopeValue(organization, shared),
  );
  return (
    <div className="scoped-navigation__tree resource-tree" {...focus}>
      <div className="scoped-navigation__header">
        <Button
          variant="outline"
          size="sm"
          icon={<IconRefreshOutline16 />}
          aria-label={shared === true ? 'Refresh shared Sandboxes' : 'Refresh organization'}
          onClick={current.reload}
        >
          Refresh
        </Button>
      </div>
      {current.state.status === 'loading' ? (
        <AsyncStatus as="p" live="polite">
          {shared === true ? 'Loading shared Sandboxes' : 'Loading organization Sandboxes'}
        </AsyncStatus>
      ) : current.state.status === 'error' ? (
        <p role="alert">{current.state.message}</p>
      ) : (
        <>
          <DeletionProgressList
            sandboxes={deleting}
            onViewStatus={(sandboxId) => onNavigate({ kind: 'sandbox', sandboxId })}
          />
          {groups.length === 0 && (statusFilter !== 'all' || deleting.length === 0) ? (
            <p>
              {statusFilter !== 'all'
                ? sandboxFilterEmpty(statusFilter, true)
                : shared === true
                  ? 'No shared Sandboxes on this page. Individually shared Agents appear in Agents view.'
                  : 'No authorized Sandboxes on this page. Agent-only grants appear in the Agent inventory.'}
            </p>
          ) : (
            <div>
              {accessSummaries.pending ? (
                <AsyncStatus as="p" live="polite" className="sr-only">
                  Checking Sandbox access…
                </AsyncStatus>
              ) : null}
              {groups.map(({ id, label, items }) => (
                <SandboxGroup
                  key={id}
                  id={id}
                  label={label}
                  items={items}
                  client={client}
                  expansion={expansion}
                  route={route}
                  onNavigate={onNavigate}
                  accessSummaries={accessSummaries}
                  onAccessChanged={current.reload}
                  statusFilter={statusFilter}
                />
              ))}
            </div>
          )}
          <div className="scoped-navigation__pages">
            <Button
              variant="outline"
              size="sm"
              aria-label="Previous Sandboxes"
              disabled={cursors.length === 1}
              onClick={() => setCursors((values) => values.slice(0, -1))}
            >
              Previous
            </Button>
            <Button
              variant="outline"
              size="sm"
              aria-label="Next Sandboxes"
              disabled={current.state.value.next === undefined}
              onClick={() => {
                if (current.state.status === 'ready') {
                  const next = current.state.value.next;
                  if (next !== undefined) setCursors((values) => [...values, next]);
                }
              }}
            >
              Next
            </Button>
          </div>
        </>
      )}
    </div>
  );
}

function SandboxGroup({
  id,
  label,
  expansion,
  items,
  client,
  route,
  accessSummaries,
  onNavigate,
  onAccessChanged,
  statusFilter,
}: {
  readonly id: string;
  readonly label: string;
  readonly expansion: TreeExpansion;
  readonly items: readonly AccessibleSandboxSummary[];
  readonly client: ResourceViewsClient;
  readonly route: AppRoute;
  readonly accessSummaries: AccessSummaries;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onAccessChanged: () => void;
  readonly statusFilter: string;
}) {
  const groupId = useId();
  const node = environmentGroupKey(id, statusFilter);
  const defaultExpanded = environmentGroupExpanded(id, statusFilter);
  const open = expansion.isExpanded(node, defaultExpanded);
  const toggleRow = (key: string) => expansion.toggle(key, !key.startsWith('sandbox:'));
  const [workspaceKeys, setWorkspaceKeys] = useState<ReadonlyMap<string, readonly string[]>>(
    () => new Map(),
  );
  const registerWorkspaces = useCallback((sandboxId: string, keys: readonly string[]) => {
    setWorkspaceKeys((previous) => new Map(previous).set(sandboxId, keys));
    return () =>
      setWorkspaceKeys((previous) => {
        const next = new Map(previous);
        next.delete(sandboxId);
        return next;
      });
  }, []);
  // Newly authorized Workspaces start expanded unless the user previously closed them.
  const expandedKeys = new Set(
    items
      .flatMap(({ id }) => [`sandbox:${id}`, ...(workspaceKeys.get(id) ?? [])])
      .filter((key) => expansion.isExpanded(key, !key.startsWith('sandbox:'))),
  );
  const selectedKey =
    route.kind === 'sandbox'
      ? `sandbox:${route.sandboxId}`
      : route.kind === 'workspace'
        ? `workspace:${route.workspaceId}`
        : route.kind === 'agent'
          ? `agent:${route.agentId}`
          : undefined;
  return (
    <section className="resource-tree__section" aria-label={`${label} sandboxes`}>
      <button
        type="button"
        className="resource-tree__heading"
        aria-expanded={open}
        aria-controls={groupId}
        aria-label={`${open ? 'Collapse' : 'Expand'} ${label} sandboxes`}
        onClick={() => expansion.toggle(node, defaultExpanded)}
      >
        {open ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
        <span>{label}</span>
        <span className="resource-tree__count">{items.length}</span>
      </button>
      <div id={groupId} hidden={!open}>
        {open ? (
          <Tree
            aria-label={`${label} sandboxes`}
            aria-busy={accessSummaries.pending || undefined}
            expandedKeys={expandedKeys}
            onExpandedChange={toggleRow}
            selectedKey={selectedKey}
          >
            {items.map((sandbox) => (
              <SandboxBranch
                key={sandbox.id}
                client={client}
                sandbox={sandbox}
                expansion={expansion}
                route={route}
                accessSummary={accessSummaries.get(sandbox.id)}
                onNavigate={onNavigate}
                onAccessChanged={onAccessChanged}
                registerWorkspaces={registerWorkspaces}
              />
            ))}
          </Tree>
        ) : null}
      </div>
    </section>
  );
}
