import type { ActivityDelivery } from './useChannelActivity';

function messageLabel(step: string): string {
  switch (step) {
    case 'side_message':
      return 'Progress notice';
    case 'answer':
      return 'Final answer';
    case 'failure':
      return 'Answer failure notice';
    default:
      return step.replaceAll('_', ' ');
  }
}

export function deliveryStepLabel(
  delivery: ActivityDelivery,
  deliveries: readonly ActivityDelivery[],
): string {
  const messageId = delivery.platform_message_id;
  if ((delivery.step === 'platform_status' || delivery.step === 'platform_failure') && messageId) {
    const matched = deliveries.filter(
      (send) =>
        !send.step.startsWith('platform_') &&
        send.destination === delivery.destination &&
        (send.platform_message_id === messageId || send.confirmed_part_ids?.includes(messageId)) &&
        send.recipients?.some((target) =>
          delivery.recipients?.some(
            (reported) =>
              target.id === reported.id &&
              (target.thread_id ?? null) === (reported.thread_id ?? null) &&
              (target.kind === reported.kind ||
                (target.kind === 'whatsapp' && reported.kind === 'whatsapp_group')),
          ),
        ),
    );
    const [send] = matched;
    if (matched.length === 1 && send) {
      return messageLabel(send.step);
    }
  }
  return messageLabel(delivery.step);
}

export function deliveryLabel(delivery: ActivityDelivery): string {
  if (delivery.step === 'platform_status' || delivery.step === 'platform_failure') {
    switch (delivery.outcome) {
      case 'sent':
        return 'Sent by WhatsApp';
      case 'delivered':
        return 'Delivered to recipient';
      case 'read':
        return 'Read by recipient';
      case 'played':
        return 'Voice message played';
      case 'failed':
        return 'WhatsApp could not deliver this message';
    }
  }
  if (delivery.outcome === 'confirmed') {
    if (delivery.step === 'side_message') return 'Accepted by platform';
    return delivery.recipients?.some((recipient) => recipient.kind.startsWith('whatsapp'))
      ? 'Accepted by WhatsApp'
      : 'Delivery confirmed';
  }
  if (delivery.outcome === 'buffered') return 'Buffered locally';
  if (delivery.step === 'side_message' && delivery.outcome === 'unknown')
    return 'Delivery unconfirmed';
  if (delivery.outcome === 'unavailable') return 'Delivery unavailable';
  return delivery.outcome.replaceAll('_', ' ');
}

export function deliveryTime(delivery: ActivityDelivery): string | null {
  return delivery.outcome === 'confirmed' || delivery.step.startsWith('platform_')
    ? (delivery.confirmed_at ?? null)
    : delivery.observed_at;
}
