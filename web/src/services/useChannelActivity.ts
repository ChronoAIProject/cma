import { useEffect, useState } from 'react';
import { openChannelActivity } from '../data/services/activity';
import type { ActivityPage } from './channelActivitySnapshot';

export type {
  ActivityConsumer,
  ActivityDelivery,
  ActivityPage,
  ChannelActivityEvent,
} from './channelActivitySnapshot';

/** The stream's initial snapshot closes the history/live race; no polling or local timestamps. */
export function useChannelActivity(channelId: string, owner: string, active: boolean) {
  const scope = JSON.stringify([owner, channelId]);
  const [revision, setRevision] = useState(0);
  const [previousActive, setPreviousActive] = useState(active);
  const [stored, setStored] = useState<{ scope: string; page: ActivityPage }>();
  const [connection, setConnection] = useState<{
    scope: string;
    status: 'connecting' | 'live' | 'reconnecting' | 'disconnected';
  }>({ scope, status: 'connecting' });
  if (previousActive !== active) {
    setPreviousActive(active);
    if (active) setConnection({ scope, status: 'connecting' });
  }
  useEffect(() => {
    if (!active) return;
    return openChannelActivity(
      channelId,
      (page) => {
        setStored({ scope, page });
        setConnection({ scope, status: 'live' });
      },
      (status) => setConnection({ scope, status }),
    );
  }, [channelId, scope, active, revision]);
  const page = stored?.scope === scope ? stored.page : undefined;
  return {
    history: active && page?.history_available !== false ? { channelId, owner } : undefined,
    page,
    connection: connection.scope === scope ? connection.status : 'connecting',
    retry: () => {
      setConnection({ scope, status: 'connecting' });
      setRevision((value) => value + 1);
    },
  };
}

export type ChannelActivityFeed = Omit<ReturnType<typeof useChannelActivity>, 'history'> & {
  readonly history?: { readonly channelId: string; readonly owner: string };
};
