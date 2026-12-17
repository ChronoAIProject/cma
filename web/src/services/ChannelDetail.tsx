import { useEffect } from 'react';
import { isServiceDenial } from '../data/services/adapter';
import { useChannelAddress } from '../data/services/channels/detail';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { PageHeader, PageHeaderChip, type Crumb } from '../ui/PageHeader';
import { AddressedChannel } from './AddressedChannel';
import { ChannelLifecycleStatus } from './ChannelLifecycleStatus';
import { ExistingChannel } from './ExistingChannel';
import { channelEvidenceState, channelIsWritable, type ChannelEvidence } from './channelEvidence';
import { hasChannelAddress, type Channel, type ChannelListItem } from './channelTypes';
import type { Denied, ServiceSession } from './client';

export function ChannelDetail({
  evidence,
  startAtSource,
  stale,
  refreshing,
  active,
  channelsCrumb,
  session,
  denied,
  onRead,
  onUnavailable,
  refresh,
  onChanged,
  onDeleted,
}: {
  readonly evidence: ChannelEvidence;
  readonly startAtSource?: boolean;
  readonly stale: boolean;
  readonly refreshing: boolean;
  readonly channelsCrumb: Crumb;
  readonly active: boolean;
  readonly session: ServiceSession;
  readonly denied: Denied;
  readonly onRead: (channel: ChannelListItem) => void;
  readonly onUnavailable: (record: string) => void;
  readonly refresh: () => void;
  readonly onChanged: (channel?: Channel) => void;
  readonly onDeleted: () => void;
}) {
  const { channel, address } = evidence;
  const { data, error, needsRecovery, busy, open } = useChannelAddress(
    session,
    channel,
    address?.channel_id,
  );
  const checkingStatus = refreshing || busy;
  useEffect(() => {
    if (error) {
      if (isServiceDenial(error)) denied(error.status);
      onUnavailable(channel.record_id);
    } else if (data) {
      onRead(data);
    }
  }, [data, error, channel.record_id, denied, onRead, onUnavailable]);
  const readIsStale = stale || Boolean(evidence.stale);
  const deletable =
    !readIsStale &&
    !evidence.unconfirmed &&
    hasChannelAddress(channel) &&
    Number.isSafeInteger(channel.version) &&
    channel.version >= 0;
  return (
    <>
      <PageHeader
        wrapIdentity
        breadcrumb={[{ label: 'Event Gateway' }, channelsCrumb, { label: channel.definition.name }]}
        title={channel.definition.name}
        meta={
          <PageHeaderChip>
            {channel.provider.slug} · {channel.provider.level} · Version {channel.version}
          </PageHeaderChip>
        }
        actions={
          <Button
            variant="outline"
            size="sm"
            icon={<IconRefreshOutline16 />}
            aria-disabled={refreshing}
            onClick={refresh}
          >
            Refresh channel status
          </Button>
        }
      />
      <ChannelLifecycleStatus
        state={channelEvidenceState(evidence)}
        needsAddressRecovery={needsRecovery}
        refreshing={checkingStatus}
        stale={readIsStale}
      />
      {!checkingStatus && needsRecovery ? (
        <ExistingChannel channel={channel} onOpen={open} />
      ) : null}
      {!checkingStatus && error ? (
        <AsyncStatus as="p" live="assertive">
          {error.message}
        </AsyncStatus>
      ) : null}
      {address ? (
        <AddressedChannel
          channel={{ ...channel, ...address }}
          active={active}
          startAtSource={startAtSource}
          writable={channelIsWritable(evidence, readIsStale)}
          deletable={deletable}
          session={session}
          denied={denied}
          onChanged={onChanged}
          onDeleted={onDeleted}
        />
      ) : null}
    </>
  );
}
