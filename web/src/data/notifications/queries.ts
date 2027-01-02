import type { CmaWebClient } from '../../api/client';
import type { OperatorClient } from '../../operator/client';
import { useCommand } from '../command';
import { useDomainQuery, useReadScope } from '../readScope';

export type NotificationsClient = NonNullable<CmaWebClient['notifications']>;

export function useNotificationList(api: NotificationsClient, active: boolean, cursor?: string) {
  return useDomainQuery(
    'notifications',
    api,
    ['inbox', cursor],
    (signal) => api.list(cursor, { signal }),
    {
      enabled: active,
      retry: false,
    },
  );
}

export function useNotificationItem(api: NotificationsClient, active: boolean, id?: string) {
  return useDomainQuery('notifications', api, ['item', id], (signal) => api.open(id!, { signal }), {
    enabled: active && id !== undefined,
    retry: false,
  });
}

export function useNotificationReaderActions(api: NotificationsClient) {
  const scope = useReadScope('notifications', api);
  const mark = useCommand({
    send: (target: { id: string } | { watermark: string }, { signal }) =>
      'id' in target
        ? api.markRead(target.id, { signal })
        : api.markAllRead(target.watermark, { signal }),
    invalidate: [{ queryKey: scope }],
  });
  const present = useCommand({ send: api.present.bind(api) });
  return { mark, present };
}

export function useNotificationAdminActions(api: NotificationsClient) {
  const scope = useReadScope('notifications', api);
  const preview = useCommand({ send: api.preview.bind(api) });
  const send = useCommand({ send: api.send.bind(api), invalidate: [{ queryKey: scope }] });
  const withdraw = useCommand({ send: api.withdraw.bind(api), invalidate: [{ queryKey: scope }] });
  return { preview, send, withdraw };
}

export function useNotificationRecipients(operator: OperatorClient | undefined, text: string) {
  const bytes = new TextEncoder().encode(text).length;
  return useDomainQuery(
    'operator',
    operator ?? useNotificationRecipients,
    ['notification-recipients', text],
    (signal) => operator!.admin.searchActivityActors(text, { signal }),
    {
      enabled: operator !== undefined && bytes >= 2 && bytes <= 128 && !/\p{Cc}/u.test(text),
      retry: false,
    },
  );
}
