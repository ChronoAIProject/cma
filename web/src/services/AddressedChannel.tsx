import { useCallback, useId, useMemo, useState, type ReactNode } from 'react';
import { useDeleteChannel } from '../data/services/channels/delete';
import { can, type Denied, type ServiceSession } from './client';
import { ChannelStudio } from './studio/ChannelStudio';
import { DeleteChannel } from './DeleteChannel';
import type { Channel } from './channelTypes';
import { ChannelMap } from './ChannelMap';
import { Inspector } from './studio/Inspector';
import { ChannelNodeTests } from './ChannelNodeTests';
import { ChannelOutboundMessage } from './ChannelOutboundMessage';
import {
  channelNodes,
  currentSelection,
  producerLayoutChanged,
  selectionKey,
  type ChannelSelection,
} from './channelTopology';
import { ChannelActivityView } from './ChannelActivity';
import { ChannelActivityPreview } from './ChannelActivityPreview';
import { useChannelActivity } from './useChannelActivity';
import { ProfileRevisionPanel } from './ProfileRevisionPanel';
import { ChannelPartitionRecovery } from './ChannelPartitionRecovery';
import { recoveryConsumers } from './partitionRecovery';
import type { DraftPreview } from './studio/configurationPreview';
type StudioNode = Exclude<ChannelSelection, { kind: 'toolsets' }>;
type StudioLocation = {
  node: StudioNode;
  pane: 'overview' | 'activity' | 'send' | 'toolsets';
  open: boolean;
};

export function AddressedChannel({
  channel,
  active,
  startAtSource,
  writable,
  deletable,
  session,
  denied,
  onChanged,
  onDeleted,
}: {
  readonly channel: Channel;
  readonly active: boolean;
  readonly startAtSource?: boolean;
  readonly writable: boolean;
  readonly deletable: boolean;
  readonly session: ServiceSession;
  readonly denied: Denied;
  readonly onChanged: (channel?: Channel) => void;
  readonly onDeleted: () => void;
}) {
  const inspectorId = useId();
  const deletion = useDeleteChannel(session);
  const [location, setLocation] = useState<StudioLocation>(() => {
    const first = startAtSource && channelNodes(channel).producers[0]?.selection;
    return {
      node: first && first.kind !== 'toolsets' ? first : { kind: 'channel' },
      pane: 'overview',
      open: Boolean(first),
    };
  });
  const [sendAvailable, setSendAvailable] = useState(false);
  const [recovery, setRecovery] = useState<{ consumer: string; request: number }>();
  const [editorLayout, setEditorLayout] = useState({ channel, generation: 0 });
  if (editorLayout.channel !== channel) {
    // Source drafts use array positions. Retire them if a saved slot moves or
    // changes identity, while preserving an ordinary save or append.
    const changed = producerLayoutChanged(editorLayout.channel, channel);
    setEditorLayout({ channel, generation: editorLayout.generation + Number(changed) });
  }
  const activity = useChannelActivity(channel.channel_id, session.subject, active);
  const nodes = useMemo(() => channelNodes(channel), [channel]);
  const editable = can(session, 'channels:update');
  const candidate = currentSelection(channel, location.node);
  const newProducer =
    editable && candidate.kind === 'producer' && candidate.index === nodes.producers.length;
  const editorNode =
    candidate.kind === 'channel' ||
    newProducer ||
    [...nodes.producers, ...nodes.consumers].some((node) => node.key === selectionKey(candidate))
      ? candidate
      : ({ kind: 'channel' } as const);
  const selected = location.pane === 'toolsets' ? ({ kind: 'toolsets' } as const) : editorNode;
  const inspectorSection = location.pane === 'toolsets' ? 'overview' : location.pane;
  const consumers = can(session, 'channels:read') ? recoveryConsumers(channel) : [];
  const selectNode = useCallback(
    (next: ChannelSelection, pane: 'overview' | 'send' = 'overview') => {
      setLocation((previous) =>
        next.kind === 'toolsets'
          ? { ...previous, pane: 'toolsets', open: true }
          : { node: next, pane, open: true },
      );
    },
    [],
  );
  const openActivity = () =>
    setLocation({ node: { kind: 'channel' }, pane: 'activity', open: true });
  const inspectPartition = (consumer: string) => {
    setRecovery((previous) => ({ consumer, request: (previous?.request ?? 0) + 1 }));
    openActivity();
  };
  const recoveryFor = (consumer: string) =>
    consumers.some((item) => item.id === consumer) ? () => inspectPartition(consumer) : undefined;
  const renderInspector = (fields: ReactNode, preview?: () => DraftPreview) => (
    <Inspector
      channel={channel}
      selection={selected}
      id={inspectorId}
      previewDraft={selected.kind === 'toolsets' ? undefined : preview}
      open={active && location.open}
      initialSection={inspectorSection}
      onSelect={selectNode}
      sendAvailable={sendAvailable}
      testsAvailable={!newProducer}
      onClose={() => {
        setRecovery(undefined);
        setLocation((previous) => ({ ...previous, open: false }));
      }}
      renderSend={
        editable
          ? (onConfigureRoutes) => (
              <ChannelOutboundMessage
                onConfigureRoutes={onConfigureRoutes}
                writable={writable}
                owner={session.subject}
                onAvailability={setSendAvailable}
                channel={channel}
                selection={selected}
                denied={denied}
                onOpenProducer={(index) => {
                  const producer = nodes.producers[index];
                  if (producer) selectNode(producer.selection, 'send');
                }}
              />
            )
          : undefined
      }
      tests={
        can(session, 'channels:test') ? (
          <div hidden={newProducer}>
            <ChannelNodeTests
              writable={writable}
              channelId={channel.channel_id}
              channelVersion={channel.version}
              selection={selected}
              denied={denied}
            />
          </div>
        ) : undefined
      }
      activity={
        selected.kind === 'channel' ? (
          <ChannelActivityView
            feed={activity}
            inspectPartition={recoveryFor}
            recovery={
              consumers.length ? (
                <ChannelPartitionRecovery
                  key={JSON.stringify([
                    session.subject,
                    channel.record_id,
                    channel.channel_id,
                    channel.version,
                    recovery?.request,
                  ])}
                  channel={channel}
                  session={session}
                  active={active && location.open}
                  writable={writable}
                  consumers={consumers}
                  requested={recovery}
                  denied={denied}
                />
              ) : undefined
            }
          />
        ) : undefined
      }
      danger={
        selected.kind === 'channel' && can(session, 'channels:delete') ? (
          <DeleteChannel
            allowed={deletable}
            channel={channel}
            deletion={deletion}
            denied={denied}
            onDone={onDeleted}
          />
        ) : undefined
      }
    >
      {fields}
    </Inspector>
  );
  return (
    <div className="channel-workspace">
      <ChannelMap
        channel={channel}
        toolsets={nodes.toolsets}
        selection={selected}
        activityPreview={<ChannelActivityPreview feed={activity} />}
        onActivity={openActivity}
        onSelect={selectNode}
        inspectorId={inspectorId}
        canAddProducer={editable && writable}
      />
      {editable ? (
        <ChannelStudio
          key={editorLayout.generation}
          active={active && location.open}
          resumeDraftOnOpen={inspectorSection !== 'activity' && selected.kind !== 'toolsets'}
          writable={writable}
          channel={channel}
          section={editorNode}
          denied={denied}
          onDone={onChanged}
          renderEditor={renderInspector}
        />
      ) : (
        renderInspector(
          <p className="channel-field-hint">You have read-only access to this configuration.</p>,
        )
      )}
      {active ? (
        <ProfileRevisionPanel
          channel={channel}
          key={channel.channel_id}
          subject={session.subject}
          writable={editable && writable}
          denied={denied}
          onChanged={onChanged}
        />
      ) : null}
    </div>
  );
}
