import { segment, serviceRequest } from '../../services/client';
import type { OutboundDraft } from '../../services/outboundJournal';
import { validOutboundReceipt } from '../../services/outboundStatus';

type PreviousAction = 'read' | 'send' | 'cancel';

export function outboundPath(channelId: string) {
  return `/v1/channels/${segment(channelId)}/outbound-messages`;
}

export function requestOutboundReceipt(
  base: string,
  request:
    | { action: 'prepare'; draft: OutboundDraft }
    | { action: PreviousAction; draft: OutboundDraft; deliveryId: string },
  signal: AbortSignal,
) {
  const { action, draft } = request;
  const deliveryId = 'deliveryId' in request ? request.deliveryId : undefined;
  const target =
    deliveryId !== undefined
      ? `${base}/${segment(deliveryId)}${action === 'send' ? '/send' : ''}`
      : base;
  const timeout =
    action === 'send' && draft.body.message.native_attachments?.length ? 65000 : 15000;
  return serviceRequest<unknown>('event-gateway', target, {
    method: action === 'read' ? 'GET' : action === 'cancel' ? 'DELETE' : 'POST',
    signal: AbortSignal.any([signal, AbortSignal.timeout(timeout)]),
    ...(action === 'prepare'
      ? { headers: { 'Idempotency-Key': draft.key }, body: JSON.stringify(draft.body) }
      : {}),
    ...(action === 'send' ? { body: JSON.stringify(draft.body.message) } : {}),
  }).then((value) => {
    if (
      !validOutboundReceipt(value) ||
      value.route_id !== draft.body.route_id ||
      (deliveryId !== undefined && value.delivery_id !== deliveryId)
    )
      throw new Error('The message status could not be verified. Your original request is saved.');
    return value;
  });
}
