import type { ChannelListItem } from '../../../services/channelTypes';
import type { Denied, ServiceSession } from '../../../services/client';
import { useServiceCatalogue } from '../catalogue';

export function useChannelCatalogue(session: ServiceSession, denied: Denied) {
  return useServiceCatalogue<ChannelListItem>('event-gateway', '/v1/channels', session, denied);
}
