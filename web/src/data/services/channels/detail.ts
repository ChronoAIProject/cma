import { useQuery } from '@tanstack/react-query';
import { useContext, useId, useState } from 'react';
import { channelResponseMatches } from '../../../services/channelEvidence';
import { hasChannelAddress, type ChannelListItem } from '../../../services/channelTypes';
import {
  segment,
  ServiceError,
  serviceRequest,
  type ServiceSession,
} from '../../../services/client';
import { QueryIdentityReady } from '../../queryIdentity';

const mismatch = new Error(
  'This channel ID belongs to another channel or its version could not be confirmed. Use the original ID for this record and refresh.',
);

export function useChannelAddress(
  session: ServiceSession,
  channel: ChannelListItem,
  originalAddress?: string,
) {
  const ready = useContext(QueryIdentityReady);
  const instance = useId();
  const [request, setRequest] = useState({
    channel,
    originalAddress,
    revision: 0,
    id: undefined as string | undefined,
  });
  let current = request;
  if (channel !== request.channel || originalAddress !== request.originalAddress) {
    current = { channel, originalAddress, revision: request.revision + 1, id: undefined };
    setRequest(current);
  }
  const id = current.id ?? channel.channel_id ?? originalAddress;
  const record = channel.record_id;
  const enabled = ready && !hasChannelAddress(channel);
  const query = useQuery({
    // A fresh observation, including an equal-version update, must recheck the address.
    queryKey: [
      session.subject,
      'event-gateway',
      'channel-address',
      [...session.permissions].sort(),
      record,
      instance,
      current.revision,
      id,
    ],
    enabled,
    queryFn: ({ signal }) =>
      serviceRequest<ChannelListItem>(
        'event-gateway',
        id ? `/v1/channels/${segment(id)}` : `/v1/channel-records/${segment(record)}`,
        { signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]) },
      ),
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const value = enabled ? query.data : undefined;
  const matches =
    value &&
    value.definition != null &&
    typeof value.definition === 'object' &&
    channelResponseMatches(channel, value) &&
    hasChannelAddress(value) &&
    (!id || value.channel_id === id) &&
    (!originalAddress || value.channel_id === originalAddress);
  return {
    data: matches ? value : undefined,
    error: enabled ? (query.error ?? (query.isSuccess && !matches ? mismatch : null)) : null,
    needsRecovery:
      enabled &&
      ((query.isSuccess && !matches) ||
        (query.error instanceof ServiceError && query.error.status === 404)),
    busy: !ready || (enabled && (query.isPending || query.isFetching)),
    open: (id: string) => setRequest({ ...current, revision: current.revision + 1, id }),
  };
}
