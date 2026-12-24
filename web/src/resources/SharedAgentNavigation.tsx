import { AsyncStatus } from '../ui/AsyncStatus';
import { scopeValue } from './scope';
import { useAccessSummaries } from './useAccessSummaries';
import { ResourceAccessSummary } from './ResourceAccessSummary';
import { useRef, useState } from 'react';
import type { ResourceViewsClient } from './client';
import type { AppRoute } from '../routing/routes';
import { useSharedAgentList } from '../data/resourceLists';
import { useAgentInventoryRefresh } from './AgentInventoryRefresh';
import { ResourceLink } from './ResourceLink';
import { Button, buttonClassName } from '../ui/Button';
import { SkeletonRows } from '../ui/Skeleton';
import { Tooltip } from '../ui/Tooltip';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { creationLabels } from '../agent/provenance';
import { TreeRow } from '../shell/TreeRow';
import '../shell/Tree.css';
import { Tree } from '../ui/Tree';
import { useTreeFocus } from '../shell/useTreeFocus';
import { taskStateMeta, taskStatus, taskWords } from '../shell/taskStatus';
import { agentDisplayTitle } from '../api/agentTitle';
import {
  IconAgentPresetOutline16,
  IconChevronLeftOutline14,
  IconChevronRightOutline14,
  IconRefreshOutline16,
} from '../ui/icons';
import { channelLabel } from './channelLabels';
import styles from './ScopedNavigation.module.css';

/** Narrow grants are listed as Agents, without fetching unauthorized parents. */
export function SharedAgentNavigation({
  client,
  onNavigate,
  route,
  organization,
  shared = true,
  statusFilter = 'all',
}: {
  readonly client: ResourceViewsClient;
  readonly organization?: string;
  readonly shared?: boolean;
  readonly statusFilter?: string;
  readonly route?: AppRoute;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const label = shared ? 'Shared Agents' : 'Organization Agents';
  const [cursors, setCursors] = useState<readonly (string | undefined)[]>([undefined]);
  const cursor = cursors.at(-1);
  const current = useSharedAgentList(client, cursor, organization, shared, statusFilter);
  const scope = scopeValue(organization, shared);
  const refresh = useAgentInventoryRefresh(scope, current.reload);
  const refreshButton = useRef<HTMLButtonElement>(null);
  const focus = useTreeFocus(true, refreshButton);
  const page = current.state.status === 'ready' ? current.state.value : undefined;
  const stale = current.state.status === 'ready' && current.state.stale;
  const next = page?.next;
  const previousAvailable = cursors.length > 1;
  const showPages = current.state.status !== 'error' && (previousAvailable || next !== undefined);
  const { itemRef } = useFocusRecovery({
    rootRef: focus.ref,
    keys: showPages ? ['pages'] : [],
    fallbackRef: refreshButton,
  });
  const refreshBlocked =
    current.state.status === 'loading' || current.refreshing || current.retrying;
  const accessSummaries = useAccessSummaries(
    client,
    'agent',
    current.state.status === 'ready' && !current.state.stale
      ? current.state.value.items.map((row) => row.agent_id)
      : [],
    scope,
  );
  const accessPending =
    accessSummaries.pending ||
    (current.state.status === 'ready' &&
      current.state.stale === true &&
      (current.refreshing || current.state.refreshError === undefined));
  return (
    <div className={`scoped-navigation__tree ${styles.taskList}`} {...focus}>
      <div className={styles.listTools}>
        <ResourceLink
          className={buttonClassName(
            'ghost',
            'sm',
            false,
            `${styles.control} ${styles.inventoryLink}`,
          )}
          label={shared ? 'View all shared tasks' : 'View all organization tasks'}
          route={{ kind: 'inventory', shared, organization }}
          onNavigate={onNavigate}
        >
          View all
        </ResourceLink>
        <Tooltip
          className={styles.tooltip!}
          placement="top end"
          trigger={
            <Button
              ref={refreshButton}
              size="sm"
              placement={`${styles.control} ${styles.refresh}`}
              icon={<IconRefreshOutline16 />}
              aria-label="Refresh Agents"
              aria-disabled={refreshBlocked || undefined}
              onClick={() => {
                if (!refreshBlocked) refresh();
              }}
            />
          }
        >
          Refresh tasks
        </Tooltip>
      </div>
      <div className={styles.listBody}>
        {current.state.status === 'loading' ? (
          <SkeletonRows label="Loading tasks" />
        ) : current.state.status === 'error' ? (
          <p role="alert" className={`${styles.note} ${styles.error}`}>
            Couldn’t load tasks
          </p>
        ) : (
          <>
            {current.state.refreshError ? (
              <p role="alert" className={`${styles.note} ${styles.error}`}>
                Couldn’t refresh tasks
              </p>
            ) : null}
            {current.state.value.items.length === 0 ? (
              current.state.refreshError ? null : (
                <AsyncStatus as="p" live="polite" className={styles.note}>
                  {statusFilter !== 'all'
                    ? 'No matching tasks'
                    : shared
                      ? 'No shared tasks'
                      : 'No tasks'}
                </AsyncStatus>
              )
            ) : (
              <>
                {accessPending ? (
                  <AsyncStatus as="p" live="polite" className="sr-only">
                    Checking Agent access…
                  </AsyncStatus>
                ) : null}
                <Tree
                  className="agent-navigation shared-agent-navigation"
                  aria-label={label}
                  aria-busy={accessPending || undefined}
                  selectedKey={route?.kind === 'agent' ? `agent:${route.agentId}` : undefined}
                >
                  {current.state.value.items.map((row) => (
                    <TreeRow
                      key={row.agent_id}
                      nodeId={`agent:${row.agent_id}`}
                      level={1}
                      label={
                        page?.titles.get(row.agent_id) ??
                        agentDisplayTitle({
                          id: row.agent_id,
                          title: row.title === 'New Agent' ? undefined : row.title,
                        })
                      }
                      icon={<IconAgentPresetOutline16 />}
                      route={{ kind: 'agent', agentId: row.agent_id }}
                      selected={route?.kind === 'agent' && route.agentId === row.agent_id}
                      disabled={stale}
                      meta={
                        <>
                          <span
                            title={
                              taskWords[
                                taskStatus({ status: row.status, taskStatus: row.task_status })
                              ]
                            }
                          >
                            {taskStateMeta(
                              taskStatus({ status: row.status, taskStatus: row.task_status }),
                              stale,
                            )}
                          </span>
                          <span title={creationLabels[row.creation_origin]}>
                            {creationLabels[row.creation_origin]}
                          </span>
                          <span title={channelLabel(row.channel_usage)}>
                            {channelLabel(row.channel_usage)}
                          </span>
                          <ResourceAccessSummary
                            compact
                            value={
                              accessPending
                                ? { status: 'pending' }
                                : accessSummaries.get(row.agent_id)
                            }
                          />
                        </>
                      }
                      onNavigate={onNavigate}
                    />
                  ))}
                </Tree>
              </>
            )}
          </>
        )}
        {showPages ? (
          <div
            ref={itemRef('pages')}
            className={styles.pagination}
            role="group"
            aria-label="Task pages"
          >
            <Button
              size="sm"
              placement={styles.control}
              icon={<IconChevronLeftOutline14 />}
              aria-label="Previous Agents"
              disabled={stale || !page || !previousAvailable}
              onClick={() => setCursors((values) => values.slice(0, -1))}
            >
              Previous
            </Button>
            <Button
              size="sm"
              placement={`${styles.control} ${styles.next}`}
              icon={<IconChevronRightOutline14 />}
              aria-label="Next Agents"
              disabled={stale || next === undefined}
              onClick={() => {
                if (next !== undefined) setCursors((values) => [...values, next]);
              }}
            >
              Next
            </Button>
          </div>
        ) : null}
      </div>
    </div>
  );
}
