import { useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { Cmaeg } from '../../api-client/cmaeg';
import type { ChannelConfigurationView } from '../../api-client/cmaeg/types';
import { ApiError } from '../../api-client/errors';
import type { RevisionAction } from '../../services/channelProfileRevision';
import { channelResponseMatches } from '../../services/channelEvidence';
import type { Channel } from '../../services/channelTypes';
import { segment, serviceRequest, ServiceError, type Denied } from '../../services/client';
import { useCommand } from '../command';
import { useQuerySession } from '../queryIdentity';

export const gateway = new Cmaeg({
  baseUrl: '/api/event-gateway',
  requestTimeoutMs: 15_000,
  fetch: async (input, init) => {
    const response = await fetch(input, init);
    // Older proxies can return permission errors or missing routes before the gateway formats a problem.
    if ([401, 403, 404].includes(response.status)) {
      await response.body?.cancel();
      return Response.json(
        { status: response.status, title: 'Channel request unavailable' },
        { status: response.status },
      );
    }
    return response;
  },
});

export function reportRevisionDenial(error: unknown, denied: Denied) {
  if (!(error instanceof ApiError || error instanceof ServiceError)) return false;
  if (error.status !== 401 && error.status !== 403) return false;
  denied(error.status);
  return true;
}

type Availability =
  | { kind: 'observed'; view: ChannelConfigurationView }
  | { kind: 'verified_address' | 'unknown' | 'conflict' | 'unavailable' };

async function readConfiguration(channel: Channel, signal: AbortSignal): Promise<Availability> {
  const channelId = channel.channel_id;
  try {
    const view = await gateway.getChannelConfigurationView(channelId, { signal });
    return { kind: 'observed', view };
  } catch (error) {
    signal.throwIfAborted();
    if (!(error instanceof ApiError) || error.status !== 404) throw error;
    // A missing view can only indicate legacy support if its parent channel is still readable.
    const address = await serviceRequest<Channel>(
      'event-gateway',
      `/v1/channels/${segment(channelId)}`,
      { signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]) },
    );
    return {
      kind:
        address.channel_id === channelId &&
        address.version === channel.version &&
        channelResponseMatches(channel, address)
          ? 'verified_address'
          : 'unavailable',
    };
  }
}

export function useProfileRevisionRead(
  channel: Channel,
  subject: string,
  writable: boolean,
  sequence: number,
) {
  const instance = useId();
  const session = useQuerySession();
  const enabled = session.ready && (session.subject === undefined || session.subject === subject);
  const key = [
    subject,
    'event-gateway',
    'configuration-view',
    session.epoch,
    instance,
    channel.channel_id,
    channel.record_id,
    channel.version,
    channel.definition.profile_digest ?? null,
    channel.definition.owner ?? channel.owner ?? null,
    writable,
    sequence,
  ];
  // The key contains the address and evidence that affect the observation. The
  // signal is canceled by both the query and the authenticated session.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      readConfiguration(
        channel,
        session.signal ? AbortSignal.any([signal, session.signal]) : signal,
      ),
    enabled,
    gcTime: 0,
    retry: false,
    structuralSharing: false,
    refetchOnReconnect: false,
    refetchOnWindowFocus: false,
  });
  return {
    enabled,
    data: enabled && !query.isFetching && !query.isError ? query.data : undefined,
    error: enabled ? query.error : null,
  };
}

export function useProfileRevisionCommand(channel: string) {
  return useCommand({
    send({ action, allowed }: { action: RevisionAction; allowed: () => boolean }, { signal }) {
      if (!allowed()) return Promise.resolve(undefined);
      return action.kind === 'baseline'
        ? gateway.baselineChannelProfileRevisions(
            channel,
            { expected_version: action.version },
            { signal },
          )
        : gateway.publishChannelProfileRevision(channel, action.body, { signal });
    },
  });
}
