import { useCallback, useId, useMemo, useState, type ReactNode } from 'react';
import { useDeleteChannel } from '../data/services/channels/delete';
import { can, type Denied, type ServiceSession } from './client';
import { ChannelEditor, DeleteChannel, type Channel } from './ChannelEditor';
import { ChannelMap } from './ChannelMap';
import { NodeInspector } from './NodeInspector';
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
  const startingNode = startAtSource ? channelNodes(channel).producers[0]?.selection : undefined;
  const [inspecting, setInspecting] = useState(Boolean(startingNode));
  const [sendAvailable, setSendAvailable] = useState(false);
  const [inspectorSection, setInspectorSection] = useState<'overview' | 'activity' | 'send'>(
    'overview',
  );
  const [selection, setSelection] = useState<ChannelSelection>(startingNode ?? { kind: 'channel' });
  const [editorSelection, setEditorSelection] = useState<
    Exclude<ChannelSelection, { kind: 'toolsets' }>
  >(startingNode?.kind === 'producer' ? startingNode : { kind: 'channel' });
  const [recovery, setRecovery] = useState<{ consumer: string; request: number }>();
  const [editorLayout, setEditorLayout] = useState({ channel, generation: 0 });
  if (editorLayout.channel !== channel) {
    // Source drafts use array positions. Retire them if a saved slot moves or
    // changes identity, while preserving an ordinary save or append.
    const changed = producerLayoutChanged(editorLayout.channel, channel);
    setEditorLayout({ channel, generation: editorLayout.generation + Number(changed) });
  }
  const current = channel;
  const activity = useChannelActivity(current.channel_id, session.subject, active);
  const nodes = useMemo(() => channelNodes(current), [current]);
  const editable = can(session, 'channels:update');
  const candidate = currentSelection(current, selection);
  const newProducer =
    editable && candidate.kind === 'producer' && candidate.index === nodes.producers.length;
  const exists =
    candidate.kind === 'channel' ||
    candidate.kind === 'toolsets' ||
    newProducer ||
    [...nodes.producers, ...nodes.consumers].some((node) => node.key === selectionKey(candidate));
  const selected: ChannelSelection = exists ? candidate : { kind: 'channel' };
  const retainedEditorSelection = currentSelection(current, editorSelection);
  const canRead = can(session, 'channels:read');
  const consumers = canRead ? recoveryConsumers(current) : [];
  const selectNode = useCallback(
    (next: ChannelSelection, section: 'overview' | 'send' = 'overview') => {
      setInspectorSection(section);
      setSelection(next);
      if (next.kind !== 'toolsets') setEditorSelection(next);
      setInspecting(true);
    },
    [],
  );
  const openActivity = () => {
    setSelection({ kind: 'channel' });
    setEditorSelection({ kind: 'channel' });
    setInspectorSection('activity');
    setInspecting(true);
  };
  const inspectPartition = (consumer: string) => {
    setRecovery((previous) => ({ consumer, request: (previous?.request ?? 0) + 1 }));
    openActivity();
  };
  const recoveryFor = (consumer: string) =>
    consumers.some((item) => item.id === consumer) ? () => inspectPartition(consumer) : undefined;
  const renderInspector = (fields: ReactNode, preview?: () => DraftPreview) => (
    <NodeInspector
      channel={current}
      selection={selected}
      id={inspectorId}
      previewDraft={selected.kind === 'toolsets' ? undefined : preview}
      open={active && inspecting}
      initialSection={inspectorSection}
      onSelect={selectNode}
      sendAvailable={sendAvailable}
      testsAvailable={!newProducer}
      onClose={() => {
        setRecovery(undefined);
        setInspecting(false);
      }}
      send={
        editable ? (
          <ChannelOutboundMessage
            writable={writable}
            owner={session.subject}
            onAvailability={setSendAvailable}
            channel={current}
            selection={selected}
            denied={denied}
            onOpenProducer={(index) => {
              const producer = nodes.producers[index];
              if (producer) selectNode(producer.selection, 'send');
            }}
          />
        ) : undefined
      }
      tests={
        can(session, 'channels:test') ? (
          <div hidden={newProducer}>
            <ChannelNodeTests
              writable={writable}
              channelId={current.channel_id}
              channelVersion={current.version}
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
                    current.record_id,
                    current.channel_id,
                    current.version,
                    recovery?.request,
                  ])}
                  channel={current}
                  session={session}
                  active={active && inspecting}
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
            channel={current}
            deletion={deletion}
            denied={denied}
            onDone={onDeleted}
          />
        ) : undefined
      }
    >
      {fields}
    </NodeInspector>
  );
  return (
    <div className="channel-workspace">
      <ChannelMap
        channel={current}
        toolsets={nodes.toolsets}
        selection={selected}
        activityPreview={<ChannelActivityPreview feed={activity} />}
        onActivity={openActivity}
        onSelect={selectNode}
        inspectorId={inspectorId}
        canAddProducer={editable && writable}
      />
      {editable ? (
        <ChannelEditor
          key={editorLayout.generation}
          active={active && inspecting}
          resumeDraftOnOpen={inspectorSection !== 'activity' && selected.kind !== 'toolsets'}
          writable={writable}
          channel={current}
          section={selected.kind === 'toolsets' ? retainedEditorSelection : selected}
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
          channel={current}
          key={current.channel_id}
          subject={session.subject}
          writable={editable && writable}
          denied={denied}
          onChanged={onChanged}
        />
      ) : null}
    </div>
  );
}
