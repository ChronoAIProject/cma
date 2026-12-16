import { useChannelWriteGuard } from './useChannelWriteGuard';
import { useState } from 'react';
import { isServiceDenial } from '../data/services/adapter';
import type { useDeleteChannel } from '../data/services/channels/delete';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import actions from './ServiceActions.module.css';
import type { Channel } from './channelTypes';
import type { Denied } from './client';
export function DeleteChannel({
  channel,
  deletion,
  allowed = true,
  onDone,
  denied,
}: {
  readonly channel: Channel;
  readonly deletion: ReturnType<typeof useDeleteChannel>;
  readonly allowed?: boolean;
  readonly onDone: () => void;
  readonly denied: Denied;
}) {
  const canDelete = useChannelWriteGuard(allowed);
  const [confirm, setConfirm] = useState(false);
  const { busy, run } = deletion;
  const [error, setError] = useState<string>();
  return (
    <div>
      {confirm ? (
        <>
          <p>
            Delete {channel.definition.name}? This disconnects its provider and stops incoming event
            delivery. Cleanup can be refused; the record is kept until deletion is confirmed.
          </p>
          <div className={actions.formActions}>
            <Button
              variant="danger"
              size="sm"
              disabled={!allowed || busy}
              onClick={() => {
                if (!canDelete() || busy) return;
                setError(undefined);
                void run(
                  { channel_id: channel.channel_id, version: channel.version },
                  onDone,
                  (e) => {
                    if (isServiceDenial(e)) denied(e.status);
                    setError(
                      e instanceof Error
                        ? e.message
                        : 'Deletion is unconfirmed. Refresh the channel before retrying.',
                    );
                  },
                );
              }}
            >
              {busy ? 'Deleting…' : 'Confirm delete'}
            </Button>
            <Button variant="outline" size="sm" disabled={busy} onClick={() => setConfirm(false)}>
              Cancel
            </Button>
          </div>
        </>
      ) : (
        <Button
          variant="danger"
          size="sm"
          disabled={!allowed}
          onClick={() => {
            if (canDelete()) setConfirm(true);
          }}
        >
          Delete channel
        </Button>
      )}
      {error ? <Alert tone="error">{error}</Alert> : null}
    </div>
  );
}
