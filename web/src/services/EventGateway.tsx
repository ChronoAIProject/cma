import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { TreeRow } from '../shell/TreeRow';
import { Tree } from '../ui/Tree';
import { useTreeFocus } from '../shell/useTreeFocus';
import type { SidebarNewAgent } from '../shell/Sidebar';
import { useChannelCatalogue } from '../data/services/channels/catalogue';
import { IconBranchOutline16, IconRefreshOutline16 } from '../ui/icons';
import '../shell/Tree.css';
import { Button } from '../ui/Button';
import { routePath } from '../routing/routes';
import { PageHeader, type Crumb } from '../ui/PageHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { focusElement } from '../ui/focus/focusElement';
import { can, type Denied, type ServiceSession } from './client';
import { PageStatus } from './data';
import { ChannelStudio } from './studio/ChannelStudio';
import type { Channel } from './channelTypes';
import { GatewayWelcome } from './GatewayWelcome';
import { AsyncStatus } from '../ui/AsyncStatus';
import { compactRecordDate, GatewayRecordMeta } from './GatewayRecordMeta';
import { ChannelDetail } from './ChannelDetail';
import { ChannelLifecycleStatus } from './ChannelLifecycleStatus';
import { channelEvidenceState } from './channelEvidence';
import { useChannelRecords } from './useChannelRecords';
import { duplicateChannelLabels } from './channelLabels';
import { RelayCapabilitiesProvider } from './RelayCapabilities';
import {
  clearNewChannelDraft,
  readNewChannelDraft,
  setNewChannelDraftOpen,
} from './channelForm/newChannelDraft';
import { RecoverChannelCreation } from './channelForm/RecoverChannelCreation';
import './EventGateway.css';

export interface EventGatewaySlots {
  readonly sidebar: ReactNode;
  readonly createAction?: SidebarNewAgent;
  readonly content: ReactNode;
}
interface EventGatewayProps {
  readonly session: ServiceSession;
  readonly denied: Denied;
  readonly children?: (slots: EventGatewaySlots) => ReactNode;
  readonly onNavigate?: () => void;
  readonly active?: boolean;
}
export function EventGateway(props: EventGatewayProps) {
  const identity = JSON.stringify([props.session.subject, [...props.session.permissions].sort()]);
  return (
    <RelayCapabilitiesProvider key={identity} denied={props.denied} session={props.session}>
      <ChannelRegistry {...props} />
    </RelayCapabilitiesProvider>
  );
}

function ChannelRegistry(props: EventGatewayProps) {
  const channels = useChannelCatalogue(props.session, props.denied);
  if (channels.refused) return null;
  // A same-owner identity recheck withdraws observations temporarily. Keep
  // the editor mounted under the withheld service session until it settles.
  return (
    <EventGatewayBody
      {...props}
      active={props.active !== false && !channels.withdrawn}
      channels={channels}
    />
  );
}

function EventGatewayBody({
  session,
  denied,
  children,
  onNavigate,
  active = true,
  channels,
}: EventGatewayProps & { readonly channels: ReturnType<typeof useChannelCatalogue> }) {
  const canCreate = can(session, 'channels:create');
  const [recovered, setRecovered] = useState(() =>
    canCreate ? readNewChannelDraft(session.subject) : undefined,
  );
  const [selected, setSelected] = useState<string>();
  const [selectionRevision, setSelectionRevision] = useState(0);
  const focusedSelectionRevision = useRef(0);
  const [visited, setVisited] = useState<readonly string[]>([]);
  const [creating, setCreating] = useState(recovered?.open ?? false);
  const contentId = useId();
  const [createOrigin, setCreateOrigin] = useState<HTMLElement | null>(null);
  const [restoreRevision, setRestoreRevision] = useState(0);
  const restoredRevision = useRef(0);
  useEffect(() => {
    // The drawer restores its opener during passive cleanup. Move focus after
    // it releases the main content so that creation owns the next focus.
    if (!active) return;
    const content = document.getElementById(contentId);
    if (creating) {
      focusElement(content?.querySelector<HTMLElement>('.gateway-create-header h1'));
    } else if (restoreRevision !== restoredRevision.current) {
      restoredRevision.current = restoreRevision;
      focusElement(createOrigin);
      if (document.activeElement === createOrigin) return;
      const welcome = content?.querySelector<HTMLButtonElement>('.gateway-welcome button');
      const heading = content?.querySelector<HTMLElement>('.gateway-detail:not([hidden]) h1');
      focusElement(welcome ?? heading);
    }
  }, [active, creating, restoreRevision, createOrigin, contentId]);
  useEffect(() => {
    if (!active || creating || selectionRevision === focusedSelectionRevision.current) return;
    focusedSelectionRevision.current = selectionRevision;
    // Like creation focus, this runs after the drawer has released the workspace.
    const content = document.getElementById(contentId);
    focusElement(content?.querySelector<HTMLElement>('.gateway-detail:not([hidden]) h1'));
  }, [active, creating, selectionRevision, contentId]);
  const [createStarted, setCreateStarted] = useState(recovered !== undefined);
  const [createPending, setCreatePending] = useState(false);
  const [created, setCreated] = useState<Channel>();
  const [deleted, setDeleted] = useState<readonly string[]>([]);
  const evidence = useChannelRecords(channels.value, created);
  const refresh = () => {
    evidence.beginRefresh();
    channels.refresh();
  };
  const requestRefresh = () => {
    if (!channels.busy) refresh();
  };
  const stale = channels.busy || Boolean(channels.error);
  const rows =
    channels.value?.items ??
    (channels.error ? [...evidence.records.values()].map((value) => value.channel) : []);
  const items = (
    created && !rows.some((row) => row.record_id === created.record_id) ? [created, ...rows] : rows
  )
    .filter((row) => !deleted.includes(row.record_id))
    .map((row) => evidence.records.get(row.record_id)!.channel);
  const labels = duplicateChannelLabels(items);
  // Nothing is open until somebody chooses a channel: the page opens on the
  // welcome surface until a channel is selected.
  const workspaces = [...new Set([...visited, ...(selected ? [selected] : [])])]
    .filter((id) => !deleted.includes(id))
    .flatMap((id) => {
      const record = evidence.records.get(id);
      return record ? [record.channel] : [];
    });
  const current = workspaces.find((row) => row.record_id === selected);
  const title = active && (creating ? 'New channel' : current?.definition.name);
  useDocumentTitle(title || 'Event Gateway', 'task');
  const retain = () => {
    if (current) setVisited((previous) => [...new Set([...previous, current.record_id])]);
  };
  const select = (id: string) => {
    if (sidebarRoot.current?.closest('[role="dialog"][aria-modal="true"]'))
      setSelectionRevision((value) => value + 1);
    retain();
    setVisited((previous) => [...new Set([...previous, id])]);
    setSelected(id);
    setCreating(false);
    setNewChannelDraftOpen(session.subject, false);
    onNavigate?.();
  };
  const startCreate = () => {
    retain();
    setCreateOrigin(document.activeElement instanceof HTMLElement ? document.activeElement : null);
    setCreateStarted(true);
    setCreating(true);
    setNewChannelDraftOpen(session.subject, true);
    onNavigate?.();
  };
  const exitCreate = () => {
    setRestoreRevision((value) => value + 1);
    setCreating(false);
    setNewChannelDraftOpen(session.subject, false);
  };
  const cancelCreate = () => {
    setRestoreRevision((value) => value + 1);
    setCreating(false);
    if (createPending || recovered?.record) {
      setNewChannelDraftOpen(session.subject, false);
      return;
    }
    setCreateStarted(false);
    setRecovered(undefined);
    clearNewChannelDraft(session.subject);
  };
  const finishCreate = (channel?: Channel) => {
    if (channel) {
      setSelectionRevision((value) => value + 1);
      setCreated(channel);
      setSelected(channel.record_id);
    }
    setCreating(false);
    setCreateStarted(false);
    setCreatePending(false);
    setRecovered(undefined);
    refresh();
  };
  const showChannels = () => {
    retain();
    setSelected(undefined);
  };
  const homeHref = routePath({ kind: 'event_gateway' });
  // A channel's breadcrumb returns home; its editor stays mounted.
  const channelsCrumb: Crumb = {
    label: 'Channels',
    href: homeHref,
    onSelect: showChannels,
  };
  const welcome = !creating && !current;
  const welcomeError = welcome && !channels.value ? channels.error : undefined;
  const sidebarError = welcomeError ? undefined : channels.error;
  const contentRoot = useRef<HTMLDivElement>(null);
  const welcomeHeading = useRef<HTMLHeadingElement>(null);
  const sidebarRoot = useRef<HTMLElement>(null);
  const refreshButton = useRef<HTMLButtonElement>(null);
  const channelFocus = useTreeFocus(active, refreshButton);
  const welcomeRecovery = useFocusRecovery({
    rootRef: contentRoot,
    keys: welcomeError ? ['retry'] : [],
    fallbackRef: welcomeHeading,
    active,
  });
  const sidebarRecovery = useFocusRecovery({
    rootRef: sidebarRoot,
    keys: sidebarError ? ['retry'] : [],
    fallbackRef: refreshButton,
    active,
  });
  const sidebar = (
    <section
      ref={sidebarRoot}
      className="gateway-sidebar"
      aria-label="Channels"
      hidden={channels.withdrawn}
      inert={channels.withdrawn || undefined}
    >
      <div className="gateway-sidebar__heading">
        <button
          ref={refreshButton}
          type="button"
          className="navigation-filters__toggle"
          aria-disabled={channels.busy}
          onClick={requestRefresh}
          aria-label="Refresh channels"
          title="Refresh channels"
        >
          <IconRefreshOutline16 />
        </button>
      </div>
      <PageStatus
        busy={channels.busy}
        showSkeleton={false}
        error={sidebarError}
        errorRevision={channels.errorRevision}
        retry={requestRefresh}
        retryRef={sidebarRecovery.itemRef('retry')}
      />
      {channels.value && items.length === 0 ? (
        <AsyncStatus
          kind="empty"
          className="gateway-sidebar__empty"
          message="No channels yet."
          revision={channels.valueRevision}
        />
      ) : null}
      <div {...channelFocus}>
        <Tree
          className="agent-navigation"
          aria-label="Channels"
          selectedKey={!creating && current ? `channel:${current.record_id}` : undefined}
        >
          {items.map((channel) => {
            const createdAt =
              channel.created_at ??
              (typeof channel.definition.created_at === 'string'
                ? channel.definition.created_at
                : undefined);
            return (
              <TreeRow
                key={channel.record_id}
                nodeId={`channel:${channel.record_id}`}
                level={1}
                layout="stacked"
                label={labels.get(channel.record_id) ?? channel.definition.name}
                description={`Created ${compactRecordDate(createdAt)}`}
                icon={null}
                selected={!creating && current?.record_id === channel.record_id}
                onNavigate={() => {}}
                onActivate={() => select(channel.record_id)}
                meta={
                  <>
                    <ChannelLifecycleStatus
                      compact
                      state={channelEvidenceState(evidence.records.get(channel.record_id)!)}
                      stale={stale || Boolean(evidence.records.get(channel.record_id)!.stale)}
                    />
                    <GatewayRecordMeta
                      compact
                      createdAt={createdAt}
                      owner={channel.owner ?? channel.definition.owner}
                    />
                  </>
                }
              />
            );
          })}
        </Tree>
      </div>
      {channels.value?.next_cursor ? (
        <Button variant="outline" size="sm" disabled={channels.busy} onClick={channels.more}>
          Load more channels
        </Button>
      ) : null}
    </section>
  );
  const createActive = active && creating;
  const createHeader = (
    <PageHeader
      wrapIdentity
      breadcrumb={[
        {
          label: 'Event Gateway',
          href: homeHref,
          onSelect: () => {
            showChannels();
            exitCreate();
          },
        },
        { label: 'New channel' },
      ]}
      title="New channel"
      placement="gateway-create-header"
    />
  );
  const content = (
    <div
      ref={contentRoot}
      className="gateway-content"
      id={contentId}
      hidden={channels.withdrawn}
      inert={channels.withdrawn || undefined}
    >
      {createStarted ? (
        <section className="gateway-detail gateway-detail--create" hidden={!createActive}>
          {recovered?.record ? (
            <>
              {createHeader}
              <RecoverChannelCreation
                owner={session.subject}
                record={recovered.record}
                denied={denied}
                onFound={finishCreate}
              />
            </>
          ) : (
            <ChannelStudio
              active={createActive}
              ownerSubject={session.subject}
              recoverDraft
              initialDraft={recovered}
              onPendingChange={setCreatePending}
              onCancel={cancelCreate}
              createHeader={createHeader}
              denied={denied}
              onDone={finishCreate}
            />
          )}
          {recovered?.record && (
            <Button variant="outline" onClick={cancelCreate}>
              Cancel
            </Button>
          )}
        </section>
      ) : null}
      {workspaces.map((channel) => (
        <section
          key={channel.record_id}
          hidden={creating || channel.record_id !== current?.record_id}
          className="gateway-detail"
          aria-label={`${channel.definition.name} details`}
        >
          <ChannelDetail
            evidence={evidence.records.get(channel.record_id)!}
            startAtSource={created?.record_id === channel.record_id}
            stale={stale}
            refreshing={channels.busy}
            onRead={evidence.observe}
            onUnavailable={evidence.unavailable}
            refresh={requestRefresh}
            active={active && !creating && channel.record_id === current?.record_id}
            channelsCrumb={channelsCrumb}
            session={session}
            denied={denied}
            onChanged={(updated) => {
              if (updated) evidence.observe(updated);
              if (updated && updated.record_id === created?.record_id) setCreated(updated);
              refresh();
            }}
            onDeleted={() => {
              setDeleted((previous) => [...previous, channel.record_id]);
              if (created?.record_id === channel.record_id) setCreated(undefined);
              refresh();
            }}
          />
        </section>
      ))}
      {welcomeError ? (
        <div className="gateway-empty">
          <PageStatus
            busy={channels.busy}
            error={welcomeError}
            errorRevision={channels.errorRevision}
            retry={requestRefresh}
            retryRef={welcomeRecovery.itemRef('retry')}
          />
        </div>
      ) : welcome ? (
        <GatewayWelcome
          kind="channel"
          onCreate={canCreate ? startCreate : undefined}
          loading={channels.busy && !channels.value}
          headingRef={welcomeHeading}
        />
      ) : null}
    </div>
  );
  return children ? (
    children({
      sidebar,
      content,
      createAction:
        canCreate && !channels.withdrawn
          ? { label: 'New channel', icon: <IconBranchOutline16 />, onCreate: startCreate }
          : undefined,
    })
  ) : (
    <div
      className="gateway-layout"
      hidden={channels.withdrawn}
      inert={channels.withdrawn || undefined}
    >
      <div>
        {canCreate ? (
          <button type="button" className="sidebar__new" onClick={startCreate}>
            <IconBranchOutline16 />
            <span>New channel</span>
          </button>
        ) : null}
        {sidebar}
      </div>
      {content}
    </div>
  );
}
