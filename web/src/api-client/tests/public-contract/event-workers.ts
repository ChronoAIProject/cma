import { EventWorkerProfiles, type EventWorkerProfileInput } from './event-worker-client.js';
import type { Dispatch } from './context.js';

export const eventWorkerDispatch: Record<string, Dispatch> = {
  'POST /api/v1/event-worker-profiles': ({ client, body, command }) =>
    new EventWorkerProfiles(client.config).create(body, command),
  'GET /api/v1/event-worker-profiles': ({ client, query }) =>
    new EventWorkerProfiles(client.config).list({
      after: query.get('after') ?? undefined,
      limit: query.has('limit') ? Number(query.get('limit')) : undefined,
    }),
  'GET /api/v1/event-worker-profiles/{id}': ({ client, param }) =>
    new EventWorkerProfiles(client.config).get(param('id')),
  'GET /api/v1/event-worker-profiles/{id}/revisions/{revision}': ({ client, param }) =>
    new EventWorkerProfiles(client.config).revision(param('id'), Number(param('revision'))),
  'PUT /api/v1/event-worker-profiles/{id}': ({ client, param, body }) => {
    const input = body as { expected_revision: number; source: EventWorkerProfileInput };
    return new EventWorkerProfiles(client.config).update(
      param('id'),
      input.expected_revision,
      input.source,
    );
  },
  'DELETE /api/v1/event-worker-profiles/{id}': ({ client, param, query }) =>
    new EventWorkerProfiles(client.config).retire(
      param('id'),
      Number(query.get('expected_revision')),
    ),
};
