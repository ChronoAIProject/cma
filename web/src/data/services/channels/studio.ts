import {
  AppListSchema,
  BindingSchema,
  ConnectionPageSchema,
  createClient,
  GitHubCapabilitiesSchema,
  ResourceConnectionListSchema,
  type cmaeg,
} from '@cma/client';
import { serviceRequest } from '../../../services/client';

const service = 'event-gateway';

export async function readConnections(signal: AbortSignal, after?: string) {
  return ConnectionPageSchema(
    await serviceRequest<unknown>(
      service,
      `/v1/channel-connections${after ? `?after=${encodeURIComponent(after)}` : ''}`,
      { signal },
    ),
  );
}

export async function readGitHubApps(signal: AbortSignal, cursor?: string) {
  const [support, apps] = await Promise.all([
    serviceRequest<unknown>(service, '/v1/github/capabilities', { signal }),
    serviceRequest<unknown>(
      service,
      `/v1/github/apps${cursor ? `?cursor=${encodeURIComponent(cursor)}` : ''}`,
      { signal },
    ),
  ]);
  const capabilities = GitHubCapabilitiesSchema(support);
  return capabilities.store_ready && capabilities.native_app_webhook
    ? AppListSchema(apps)
    : undefined;
}

export async function readGitHubBinding(
  ref: string,
  app: cmaeg.AppIntegration,
  signal: AbortSignal,
) {
  const binding = BindingSchema(
    await serviceRequest<unknown>(
      service,
      `/v1/github/installation-bindings/${encodeURIComponent(ref)}`,
      { signal },
    ),
  );
  if (
    binding.app_ref !== app.app_ref ||
    binding.app_id !== app.app_id ||
    binding.status !== 'active' ||
    binding.verified_until * 1000 <= Date.now()
  )
    throw new Error('Choose an active binding for the selected App.');
  return {
    id: binding.installation_id,
    status: binding.status,
    repositories: binding.repository_ids.filter(
      (id) => !binding.excluded_repository_ids?.includes(id),
    ),
  };
}

export async function readResourceConnections(
  platform: cmaeg.ResourcePlatform,
  signal: AbortSignal,
) {
  const response = await serviceRequest<unknown>(
    'event-gateway',
    `/v1/relay-resource-connections?platform=${platform}`,
    { signal },
  );
  const { items } = ResourceConnectionListSchema(response);
  if (
    items.length > 1000 ||
    new Set(items.map((item) => item.user_service_id)).size !== items.length ||
    items.some(
      (item) =>
        item.platform !== platform ||
        !item.name.trim() ||
        item.name.length > 256 ||
        [item.user_service_id, item.catalog_service_id].some(
          (id) => !/^[a-zA-Z0-9_-]{1,128}$/.test(id),
        ),
    )
  )
    throw new Error('Invalid connection inventory');

  return items;
}

export function readStudioAgents(signal: AbortSignal) {
  return createClient().agents.list({ signal, status: 'ready', limit: 50 });
}
