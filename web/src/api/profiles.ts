import type { Cma } from '@cma/client';
import type { ProfileViewsClient } from '../profiles/client';
import { sandboxContent, workspaceContent } from './rest/profile-content';
import { agentProfileAuthoring, profileReader } from './rest/profile-documents';
import { marketplaceClient } from './rest/marketplace';

export function createProfileViewsClient(sdk: Cma): ProfileViewsClient {
  return {
    agent: agentProfileAuthoring(sdk.agentProfiles),
    workspace: profileReader(sdk.workspaceProfiles, workspaceContent.decode),
    sandbox: profileReader(sdk.sandboxProfiles, sandboxContent.decode),
    marketplace: marketplaceClient(sdk),
    authoring: {
      readCapacityBounds: async (options) => {
        const bounds = await sdk.profileAuthoring.bounds(options);
        return {
          minCpuMillis: bounds.min_cpu_millis,
          maxCpuMillis: bounds.max_cpu_millis,
          minMemoryMib: bounds.min_memory_mib,
          maxMemoryMib: bounds.max_memory_mib,
        };
      },
      listServices: async (options) =>
        (await sdk.profileAuthoring.services(options)).map((entry) => ({
          id: entry.id,
          catalogId: entry.catalog_id,
          detailUrl: entry.detail_url,
          name: entry.name,
          description: entry.description,
        })),
      listRequestableServices: async (options) => {
        const catalog = await sdk.profileAuthoring.requestableServices(options);
        if (catalog.kind === 'unsupported') return catalog;
        return {
          kind: 'complete',
          items: catalog.items.map(({ id, catalog_id, name }) => ({
            id,
            catalogId: catalog_id,
            name,
          })),
        };
      },
      searchSkills: (query, options) =>
        sdk.profileAuthoring.searchSkills({ q: query, cursor: options?.cursor }, options),
      resolveRepository: ({ url, reference }, options) =>
        sdk.profileAuthoring.resolveRepository({ url, reference }, options),
    },
  };
}
