import { useSessionMutation } from '../../command';
import { segment, serviceRequest } from '../../../services/client';
import type { Channel, ChannelListItem } from '../../../services/channelTypes';

interface ChannelSaveInput {
  readonly path: string;
  readonly method: 'POST' | 'PUT';
  readonly body: string;
}

export function useChannelSave() {
  return useSessionMutation<ChannelSaveInput, ChannelListItem>({
    send: ({ path, method, body }, { signal, idempotencyKey }) =>
      serviceRequest<ChannelListItem>('event-gateway', path, {
        method,
        body,
        signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
        headers: { 'Idempotency-Key': idempotencyKey },
      }),
  });
}

export function useChannelRecoveryCheck() {
  return useSessionMutation<string, Channel>({
    send: (record, { signal }) =>
      serviceRequest<Channel>('event-gateway', `/v1/channel-records/${segment(record)}`, {
        signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
      }),
  });
}
