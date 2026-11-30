import { Button } from '../../ui/Button';
import type { EditorSection } from './model';

export interface PendingChannelSave {
  uncertain?: boolean;
  versionConflict?: boolean;
  key: string;
  body: string;
  record: string;
  path: string;
  method: 'POST' | 'PUT';
  section: EditorSection;
  kind: 'channel' | 'routing';
  credentialKeys: readonly string[];
}

export function ChannelSaveFeedback({
  notice,
  activation,
  pending,
  busy,
  writable,
  producerPending,
  producerVersion,
  onRetry,
  onCheck,
}: {
  notice?: string;
  activation?: string;
  pending: boolean;
  busy: boolean;
  writable: boolean;
  producerPending?: Pick<PendingChannelSave, 'uncertain' | 'versionConflict'>;
  producerVersion?: number;
  onRetry: () => void;
  onCheck: () => void;
}) {
  let producerState: string | undefined;
  if (producerPending) {
    if (busy) producerState = 'Saving or checking the original producer request…';
    else if (producerPending.versionConflict)
      producerState =
        'Channel version conflict. Compare the current configuration before saving again.';
    else if (producerPending.uncertain)
      producerState = 'Save result unconfirmed. Check the original request or retry it unchanged.';
  } else if (producerVersion !== undefined) {
    producerState = `Producer settings saved in channel version ${producerVersion}. Live enforcement has not been verified here.`;
  }
  return (
    <>
      {producerState ? <p role="status">{producerState}</p> : null}
      {notice || activation ? <p role="status">{notice ?? activation}</p> : null}
      {pending ? (
        <div className="service-actions">
          <Button variant="primary" disabled={!writable || busy} onClick={onRetry}>
            {busy ? 'Submitting…' : 'Retry same request'}
          </Button>
          <Button disabled={busy} onClick={onCheck}>
            Check original channel
          </Button>
        </div>
      ) : null}
    </>
  );
}
