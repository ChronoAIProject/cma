import { useEffect } from 'react';
import { isServiceDenial } from '../data/services/adapter';
import { useChannelAddress } from '../data/services/channels/detail';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { hasChannelAddress, type ChannelListItem } from './channelTypes';
import { segment, type Denied, type ServiceSession } from './client';

/** Legacy records retain their original opaque address; never invent a replacement ID. */
export function ExistingChannel({
  channel,
  originalAddress,
  session,
  denied,
  onRead,
  onUnavailable,
}: {
  readonly channel: ChannelListItem;
  readonly originalAddress?: string;
  readonly session: ServiceSession;
  readonly denied: Denied;
  readonly onRead: (channel: ChannelListItem) => void;
  readonly onUnavailable: (record: string) => void;
}) {
  const { data, error, busy, open } = useChannelAddress(session, channel, originalAddress);
  useEffect(() => {
    if (error) {
      if (isServiceDenial(error)) denied(error.status);
      onUnavailable(channel.record_id);
    } else if (data) {
      onRead(data);
    }
  }, [data, error, channel.record_id, denied, onRead, onUnavailable]);
  if (hasChannelAddress(channel)) return null;
  return (
    <>
      <p>This existing channel keeps its original configuration and address.</p>
      {busy ? (
        <AsyncStatus as="p" live="polite">
          Loading channel endpoints…
        </AsyncStatus>
      ) : (
        <form
          className="service-form"
          onSubmit={(event) => {
            event.preventDefault();
            const id = String(new FormData(event.currentTarget).get('channel_id')).trim();
            if (id && !busy) open(id);
          }}
        >
          <label>
            Original channel ID
            <Input name="channel_id" required autoComplete="off" />
          </label>
          <p>Use the channel ID returned when this channel was created to manage it here.</p>
          <Button type="submit">Open existing channel</Button>
        </form>
      )}
      {error ? <p role="alert">{error.message}</p> : null}
      <details className="gateway-detail__section">
        <summary>Channel configuration</summary>
        <pre>{JSON.stringify(channel.definition, null, 2)}</pre>
      </details>
      <a
        className="service-link"
        href={`/event-gateway/legacy-console/channels/${segment(channel.record_id)}`}
        target="_blank"
        rel="noreferrer"
      >
        Open existing channel console
      </a>
    </>
  );
}
