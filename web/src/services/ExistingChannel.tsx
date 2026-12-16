import { Button } from '../ui/Button';
import actions from './ServiceActions.module.css';
import { Input } from '../ui/Input';
import type { ChannelListItem } from './channelTypes';
import { segment } from './client';

/** Legacy records retain their original opaque address; never invent a replacement ID. */
export function ExistingChannel({
  channel,
  onOpen,
}: {
  readonly channel: ChannelListItem;
  readonly onOpen: (id: string) => void;
}) {
  return (
    <>
      <p>This existing channel keeps its original configuration and address.</p>
      <form
        className={`service-form ${actions.actionGrid}`}
        onSubmit={(event) => {
          event.preventDefault();
          const id = String(new FormData(event.currentTarget).get('channel_id')).trim();
          if (id) onOpen(id);
        }}
      >
        <label>
          Original channel ID
          <Input name="channel_id" required autoComplete="off" />
        </label>
        <p>Use the channel ID returned when this channel was created to manage it here.</p>
        <Button type="submit" variant="primary">
          Open existing channel
        </Button>
      </form>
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
