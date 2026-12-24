import { AsyncStatus } from '../ui/AsyncStatus';
import { useAccessSummaries } from './useAccessSummaries';
import { SkeletonRows } from '../ui/Skeleton';
import { ResourceAccessSummary } from './ResourceAccessSummary';
import { useCallback, useMemo, useRef, useState } from 'react';
import type { AgentCreationCategory, AgentProvenanceInventoryOptions } from '@cma/client';
import type { ResourceViewsClient } from './client';
import { useAgentInventoryList } from '../data/resourceLists';
import { useResourceOrganizations } from '../data/resourceAccess';
import { useAgentInventoryRefresh } from './AgentInventoryRefresh';
import { creationLabels } from '../agent/provenance';
import { statusLabel, statusLabelFromWire } from '../vocabulary/status';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { isFocusAvailable } from '../ui/plate';
import { Button, buttonClassName } from '../ui/Button';
import { Picker } from '../ui/Picker';
import type { AppRoute } from '../routing/routes';
import { routePath } from '../routing/routes';
import { inventoryStatuses, type InventoryStatus } from '../routing/inventoryStatus';
import { isInventoryContinuation } from '../routing/inventoryVisit';
import type { VisitStateOf } from '../routing/visitState';
import { PageHeader } from '../ui/PageHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import styles from './AgentInventory.module.css';
import { scopeValue, scopeRoute } from './scope';
import { ExportInventoryPage } from './ExportInventoryPage';
import { channelFilters, channelQuery, channelLabel, type ChannelFilter } from './channelLabels';
import { ResourceLink } from './ResourceLink';

type Category = 'all' | AgentCreationCategory;
type InventorySelection = VisitStateOf<'inventory'>;

export interface InventoryView extends InventorySelection {
  readonly origin: Category;
  readonly channel: ChannelFilter;
}

export const defaultInventoryView: InventoryView = {
  origin: 'all',
  status: 'all',
  channel: 'all',
  cursors: [],
};

interface Props {
  readonly client: ResourceViewsClient;
  readonly organization?: string;
  readonly shared?: boolean;
  readonly initialView?: InventoryView;
  readonly visit?: {
    readonly view: InventoryView;
    readonly arrival: number | undefined;
    readonly onChange: (view: InventoryView) => void;
  };
  readonly onNavigate: (route: AppRoute) => void;
}

const loadingLabel = 'Loading tasks';

const categories: readonly { value: Category; label: string }[] = [
  { value: 'all', label: 'Any source' },
  ...Object.entries(creationLabels).map(([value, label]) => ({
    value: value as AgentCreationCategory,
    label,
  })),
];
const statuses: readonly { value: InventoryStatus; label: string }[] = [
  { value: 'all', label: 'All statuses' },
  ...inventoryStatuses.map((value) => ({ value, label: statusLabel(value) })),
];

export function readInventoryView(selection: InventorySelection | undefined): InventoryView {
  const origin = categories.find(({ value }) => value === selection?.origin)?.value;
  const channel = channelFilters.find(({ value }) => value === selection?.channel)?.value;
  return selection && origin !== undefined && channel !== undefined
    ? { ...selection, origin, channel }
    : { ...defaultInventoryView };
}

export function AgentInventory(props: Props) {
  return <Inventory key={scopeValue(props.organization, props.shared)} {...props} />;
}

function Inventory({
  client,
  organization,
  shared,
  initialView = defaultInventoryView,
  visit,
  onNavigate,
}: Props) {
  const [localView, setLocalView] = useState(initialView);
  const view = visit?.view ?? localView;
  const { origin: category, status, channel, cursors } = view;
  const updateView = visit?.onChange ?? setLocalView;
  const cursor = cursors.at(-1);
  const options = useMemo<AgentProvenanceInventoryOptions>(
    () => ({
      organization,
      shared,
      creationOrigin: category === 'all' ? undefined : category,
      status: status === 'all' ? undefined : status,
      ...channelQuery(channel),
      cursor,
      limit: 50,
    }),
    [organization, shared, category, status, channel, cursor],
  );
  const focusRoot = useRef<HTMLElement>(null);
  const visible = useCallback(() => {
    const root = focusRoot.current;
    return root !== null && isFocusAvailable(root) && !root.closest('[aria-hidden="true"]');
  }, []);
  const inventory = useAgentInventoryList(
    client,
    options,
    cursor,
    visible,
    focusRoot,
    visit?.arrival,
  );
  const scope = scopeValue(organization, shared);
  const refresh = useAgentInventoryRefresh(scope, inventory.reload, inventory.refreshExplicitly);
  const page = inventory.state.status === 'ready' ? inventory.state.value : undefined;
  const nextCursor = isInventoryContinuation(page?.next, cursor) ? page?.next : undefined;
  const emptyPage = page?.items.length === 0;
  const showRefresh = scope === '' || (page !== undefined && !emptyPage);
  const scopeButton = useRef<HTMLButtonElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef: focusRoot,
    keys: [
      ...(showRefresh ? ['refresh'] : []),
      ...(!inventory.retrying ? ['retry'] : []),
      'paging',
      'clear',
    ],
    fallbackRef: scopeButton,
  });
  const organizations = useResourceOrganizations(client);
  const choices = organizations.state.status === 'ready' ? organizations.state.value : [];
  const selected = choices.find((choice) => choice.id === organization);
  const organizationName = selected?.display_name?.trim() || 'Organization';
  const title =
    shared === true
      ? 'Shared tasks'
      : organization === undefined
        ? 'Personal tasks'
        : organizationName;
  useDocumentTitle(title, 'task');
  const scopes = [
    { value: '', label: 'Personal' },
    { value: 'shared', label: 'Shared' },
    ...choices.map((choice, index) => ({
      value: scopeValue(choice.id),
      label: choice.display_name?.trim() || `Organization ${String(index + 1)}`,
    })),
  ];
  if (organization !== undefined && selected === undefined)
    scopes.push({ value: scopeValue(organization), label: organizationName });
  const filtered = category !== 'all' || status !== 'all' || channel !== 'all';
  const canPage = page !== undefined && (cursors.length > 0 || nextCursor !== undefined);
  const canExport = inventory.state.status === 'ready' && !inventory.state.stale && !emptyPage;
  const reading = inventory.refreshing || inventory.retrying;
  const clearFilters = () => updateView(defaultInventoryView);
  let resultStatus = '';
  if (page !== undefined) {
    if (emptyPage) {
      resultStatus = filtered ? 'No matching tasks' : shared ? 'No shared tasks' : 'No tasks';
    } else {
      const count = page.items.length;
      resultStatus = `Showing ${String(count)} ${count === 1 ? 'task' : 'tasks'} on this page.`;
    }
  }
  const accessSummaries = useAccessSummaries(
    client,
    'agent',
    page?.items.map((row) => row.agent_id) ?? [],
    scope,
  );
  return (
    <section
      ref={focusRoot}
      tabIndex={-1}
      className={styles.inventory}
      aria-labelledby="inventory-title"
    >
      <div className={styles.header}>
        <div ref={itemRef('refresh')} className={styles.titleRow}>
          <PageHeader title={title} headingId="inventory-title" wrapIdentity />
          {showRefresh ? (
            <Button variant="quiet" size="responsive" onClick={refresh}>
              Refresh
            </Button>
          ) : null}
        </div>
        <div className={styles.filters} role="group" aria-label="Task filters">
          <Picker
            label="Scope"
            anchorRef={scopeButton}
            value={scope}
            options={scopes}
            onChange={(value) => onNavigate(scopeRoute(value))}
          />
          <Picker
            label="Creation origin"
            value={category}
            options={categories}
            onChange={(origin) => updateView({ ...view, origin, cursors: [] })}
          />
          <Picker
            label="Task status"
            value={status}
            options={statuses}
            onChange={(status) => updateView({ ...view, status, cursors: [] })}
          />
          <Picker
            label="Channel activity"
            value={channel}
            options={channelFilters}
            onChange={(channel) => updateView({ ...view, channel, cursors: [] })}
          />
        </div>
        {organizations.state.status === 'error' ? (
          <AsyncStatus as="p" live="polite">
            Organization choices are unavailable.{' '}
            <Button size="sm" onClick={organizations.reload}>
              Retry choices
            </Button>
          </AsyncStatus>
        ) : null}
      </div>
      <div className={styles.body} aria-busy={inventory.state.status === 'loading' || undefined}>
        <AsyncStatus
          as="p"
          live="polite"
          className={emptyPage ? styles.stateText : 'sr-only'}
          aria-atomic="true"
        >
          {resultStatus}
        </AsyncStatus>
        {emptyPage && filtered ? (
          <Button ref={itemRef('clear')} variant="outline" size="responsive" onClick={clearFilters}>
            Clear filters
          </Button>
        ) : emptyPage && !canPage && scope !== '' ? (
          <ResourceLink
            className={buttonClassName('outline', 'responsive', false, styles.action)}
            route={{ kind: 'inventory' }}
            onNavigate={onNavigate}
          >
            Back to Personal
          </ResourceLink>
        ) : null}
        <AsyncStatus
          as="p"
          live="polite"
          className={inventory.retryLater ? undefined : 'sr-only'}
          aria-label={reading ? loadingLabel : undefined}
        >
          {inventory.refreshMessage || (reading ? loadingLabel : '')}
        </AsyncStatus>
        {inventory.state.status === 'loading' ? (
          <SkeletonRows rows={5} label={loadingLabel} />
        ) : null}
        {inventory.state.status === 'error' ? (
          <div ref={itemRef('retry')} className={styles.failed}>
            <p className={styles.errorText} role="alert">
              Couldn’t load tasks
            </p>
            <Button
              variant="outline"
              size="responsive"
              onClick={refresh}
              disabled={inventory.retrying}
            >
              Try again
            </Button>
          </div>
        ) : null}
        {page === undefined ? null : (
          <>
            {emptyPage ? null : (
              <>
                {accessSummaries.pending ? (
                  <AsyncStatus as="p" live="polite" className="sr-only">
                    Checking Agent access…
                  </AsyncStatus>
                ) : null}
                <ul
                  className={styles.rows}
                  aria-label="Tasks in this scope"
                  aria-busy={accessSummaries.pending || undefined}
                >
                  {page.items.map((row) => {
                    const route: AppRoute = { kind: 'agent', agentId: row.agent_id };
                    return (
                      <li key={row.agent_id}>
                        <a
                          href={routePath(route)}
                          onClick={(event) => {
                            if (
                              event.button !== 0 ||
                              event.metaKey ||
                              event.ctrlKey ||
                              event.shiftKey ||
                              event.altKey
                            )
                              return;
                            event.preventDefault();
                            onNavigate(route);
                          }}
                        >
                          {row.title?.trim() || 'Untitled agent'}
                        </a>
                        <ResourceAccessSummary
                          className={styles.access}
                          value={accessSummaries.get(row.agent_id)}
                        />
                        <span>{statusLabelFromWire(row.status)}</span>
                        <span>{creationLabels[row.creation_origin]}</span>
                        <span>{channelLabel(row.channel_usage)}</span>
                        <time dateTime={row.created_at}>
                          {new Date(row.created_at).toLocaleDateString()}
                        </time>
                      </li>
                    );
                  })}
                </ul>
              </>
            )}
            {canPage || canExport ? (
              <footer className={styles.footer}>
                {canPage ? (
                  <nav ref={itemRef('paging')} className={styles.pages} aria-label="Task pages">
                    <Button
                      variant="outline"
                      size="responsive"
                      disabled={cursors.length === 0}
                      onClick={() => updateView({ ...view, cursors: cursors.slice(0, -1) })}
                    >
                      Previous
                    </Button>
                    <span aria-live="polite">Page {cursors.length + 1}</span>
                    <Button
                      variant="outline"
                      size="responsive"
                      disabled={nextCursor === undefined}
                      onClick={() => {
                        if (nextCursor !== undefined)
                          updateView({ ...view, cursors: [...cursors, nextCursor] });
                      }}
                    >
                      Next
                    </Button>
                  </nav>
                ) : null}
                {canExport ? (
                  <ExportInventoryPage
                    onAccessChanged={inventory.reload}
                    client={client}
                    options={options}
                    disabled={false}
                  />
                ) : null}
              </footer>
            ) : null}
          </>
        )}
      </div>
    </section>
  );
}
