import type { NotificationAudience } from '../../notifications.js';
import type { Dispatch } from './context.js';

export const notificationDispatch: Record<string, Dispatch> = {
  'POST /api/v1/admin/notifications/preview': ({ client, body }) =>
    client.notifications.preview((body as { target: NotificationAudience }).target),
  'POST /api/v1/admin/notifications': ({ client, body, command }) =>
    client.notifications.send(body, command),
  'POST /api/v1/admin/notifications/{id}/withdraw': ({ client, param, command }) =>
    client.notifications.withdraw(param('id'), command),
  'GET /api/v1/notifications': ({ client, query }) =>
    client.notifications.list(query.get('cursor') ?? undefined),
  'GET /api/v1/notifications/{id}': ({ client, param }) => client.notifications.open(param('id')),
  'PUT /api/v1/notifications/{id}/read': ({ client, param }) =>
    client.notifications.markRead(param('id')),
  'POST /api/v1/notifications/read-all': ({ client, body }) =>
    client.notifications.markAllRead((body as { watermark: string }).watermark),
  'PUT /api/v1/notifications/{id}/presentation': ({ client, param }) =>
    client.notifications.present(param('id')),
};
