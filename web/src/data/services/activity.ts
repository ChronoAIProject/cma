import { skipToken, useInfiniteQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { useQuerySession } from '../queryIdentity';
import { isServiceDenial } from './adapter';
import { segment, serviceRequest, ServiceError } from '../../services/client';
import { HistoryPageSchema } from '../../api-client/cmaeg/types/activity-history';
import { parseActivitySnapshot, type ActivityPage } from '../../services/channelActivitySnapshot';

export function openChannelActivity(
  channelId: string,
  update: (page: ActivityPage) => void,
  fail: (status: 'reconnecting' | 'disconnected') => void,
) {
  if (typeof EventSource === 'undefined') return;
  let current = true;
  const stream = new EventSource(
    `/api/event-gateway/v1/channels/${segment(channelId)}/activity/stream`,
    { withCredentials: true },
  );
  const close = () => {
    current = false;
    stream.close();
  };
  const receive = (event: MessageEvent<string>) => {
    if (!current) return;
    try {
      const page = parseActivitySnapshot(JSON.parse(event.data));
      const items = new Map(page.items.map((item) => [item.event_id, item]));
      update(items.size === page.items.length ? page : { ...page, items: [...items.values()] });
    } catch {
      close();
      fail('disconnected');
    }
  };
  stream.addEventListener('activity', receive as EventListener);
  stream.addEventListener('reset', receive as EventListener);
  stream.onerror = () => {
    if (!current) return;
    if (stream.readyState === EventSource.CLOSED) {
      close();
      fail('disconnected');
    } else {
      // Native EventSource preserves its own Last-Event-ID on reconnect.
      fail('reconnecting');
    }
  };
  return close;
}

export function readActivityHistory(
  channelId: string,
  range: { from: string; until: string },
  cursor: string | null,
  signal: AbortSignal,
) {
  const params = new URLSearchParams(cursor === null ? range : { cursor });
  return serviceRequest<unknown>(
    'event-gateway',
    `/v1/channels/${segment(channelId)}/activity/history?${params}`,
    { signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]) },
  ).then((raw) => {
    const page = HistoryPageSchema(raw);
    if (page.range.from !== range.from || page.range.until !== range.until) {
      // The server may omit redundant fractional zeros in UTC timestamps.
      if (
        Date.parse(page.range.from) !== Date.parse(range.from) ||
        Date.parse(page.range.until) !== Date.parse(range.until)
      )
        throw new Error('The activity history range could not be verified.');
    }
    if (page.next_cursor === '' || (cursor !== null && cursor === page.next_cursor))
      throw new Error('The activity history continuation could not be verified.');
    return page;
  });
}

const activityHistoryDays = 7;

export function activityHistoryRange(now = Date.now()) {
  return {
    from: new Date(now - activityHistoryDays * 86400000).toISOString(),
    until: new Date(now).toISOString(),
  };
}

export function useActivityHistory(
  channel: string,
  owner: string,
  range: ReturnType<typeof activityHistoryRange> | undefined,
) {
  const instance = useId();
  const { epoch, ready, signal: sessionSignal } = useQuerySession();
  // The session signal controls cancellation. The epoch scopes its authority.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useInfiniteQuery({
    queryKey: [owner, 'event-gateway', 'activity-history', epoch, channel, instance, range],
    enabled: ready && range !== undefined,
    queryFn: range
      ? ({ signal, pageParam }) =>
          readActivityHistory(
            channel,
            range,
            pageParam,
            sessionSignal ? AbortSignal.any([signal, sessionSignal]) : signal,
          )
      : skipToken,
    initialPageParam: null as string | null,
    getNextPageParam: (page, _pages, _cursor, consumed) =>
      page.next_cursor && !consumed.includes(page.next_cursor) ? page.next_cursor : undefined,
    gcTime: 0,
    retry: false,
    // Each cursor belongs to the sealed range opened by the user.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    refetchOnMount: false,
  });
  const error = ready ? query.error : null;
  const denied = isServiceDenial(error) || (error instanceof ServiceError && error.status === 404);
  const expired = error instanceof ServiceError && error.status === 410;
  const pages = ready && !denied ? query.data?.pages : undefined;
  const last = pages?.at(-1);
  const seen = new Set<string>();
  const items = pages?.flatMap((page) =>
    page.items.filter((item) => {
      if (seen.has(item.history_event_id)) return false;
      seen.add(item.history_event_id);
      return true;
    }),
  );
  return {
    items,
    complete: pages?.every((page) => page.coverage.complete_event_enumeration === true),
    hasMore: query.hasNextPage,
    incomplete: Boolean(last?.has_more && !query.hasNextPage),
    busy: !ready || query.isFetching,
    error: denied
      ? 'You no longer have access to these activity records.'
      : expired
        ? 'This activity history has expired. Start again to continue.'
        : error instanceof ServiceError &&
            (error.code === 'activity_history_disabled' || error.status === 501)
          ? 'Retained activity history is unavailable on this gateway.'
          : error
            ? 'Activity history could not be loaded. Try again.'
            : undefined,
    denied,
    expired,
    next: () => {
      if (!ready || denied || expired || query.isFetching) return;
      if (query.hasNextPage) void query.fetchNextPage({ cancelRefetch: false });
      else if (!last) void query.refetch({ cancelRefetch: false });
    },
  };
}
