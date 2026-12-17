import { useEffect, useRef, useState } from 'react';
import { Alert } from '../../ui/Alert';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import actions from '../ServiceActions.module.css';
import { MediaReview } from './MediaFields';
import type { OutboundDraft, OutboundIntent } from '../outboundJournal';
import { outboundStatus } from '../outboundStatus';
import { requestOutboundReceipt } from '../../data/services/outbound';
import { ServiceError, type Denied } from '../client';

export function DeliveryReceipt({ draft }: { readonly draft: OutboundDraft }) {
  const { route_id, message } = draft.body;
  return (
    <div>
      <p className="channel-field-hint">Destination: {route_id}</p>
      <p className="studio-send__preview">{message.text}</p>
      <MediaReview items={message.native_attachments ?? []} />
    </div>
  );
}

export function PreviousDeliveryReceipt({
  base,
  intent,
  retain,
  denied,
}: {
  base: string;
  intent: OutboundIntent;
  retain: (intent?: OutboundIntent) => boolean;
  denied: Denied;
}) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const active = useRef<AbortController | undefined>(undefined);
  useEffect(() => () => active.current?.abort(), []);
  const receipt = intent.receipt;
  if (!receipt) return null;
  const status = outboundStatus(receipt, intent.uncertain, intent.preparationExpired);
  async function check() {
    if (active.current || !receipt) return;
    const abort = new AbortController();
    active.current = abort;
    setPending(true);
    setError('');
    try {
      const value = await requestOutboundReceipt(
        base,
        { action: 'read', draft: intent.draft, deliveryId: receipt.delivery_id },
        abort.signal,
      );
      if (abort.signal.aborted) return;
      retain({ ...intent, receipt: value, uncertain: value.delivery?.outcome === 'unknown' });
    } catch (cause) {
      if (abort.signal.aborted) return;
      if (cause instanceof ServiceError && cause.status === 401) denied(cause.status);
      setError(
        'The previous delivery status could not be verified. Its original receipt is retained.',
      );
    } finally {
      active.current = undefined;
      if (!abort.signal.aborted) setPending(false);
    }
  }
  return (
    <section className="channel-form-section" aria-label="Previous unconfirmed delivery">
      <h4>Previous unconfirmed delivery</h4>
      <DeliveryReceipt draft={intent.draft} />
      <AsyncStatus as="p" live="polite">
        {status.message}
      </AsyncStatus>
      <DeliveryReference id={receipt.delivery_id} />
      {error ? <Alert tone="warning">{error}</Alert> : null}
      {(status.check || status.newMessage) && (
        <div className={actions.formActions}>
          {status.check ? (
            <Button variant="outline" size="sm" disabled={pending} onClick={() => void check()}>
              Check previous delivery status
            </Button>
          ) : null}
          {status.newMessage ? (
            <Button variant="outline" size="sm" disabled={pending} onClick={() => retain()}>
              Dismiss previous delivery
            </Button>
          ) : null}
        </div>
      )}
    </section>
  );
}

export function DeliveryReference({ id }: { readonly id: string }) {
  return <p className="channel-field-hint">Delivery reference: {id}</p>;
}
