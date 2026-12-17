import { AgentInventory } from './resources/AgentInventory';
import { UnavailableView } from './ConsoleViews';
import type { ResourceViewsClient } from './resources/client';
import type { AppRoute, AppRouter } from './routing/routes';
import { scopeValue } from './resources/scope';

export function ConsoleInventory({
  client,
  route,
  onScope,
  onNavigate,
}: {
  readonly client: ResourceViewsClient | undefined;
  readonly route: Extract<AppRoute, { kind: 'inventory' }>;
  readonly onScope: (scope: string) => void;
  readonly onNavigate: AppRouter['navigate'];
}) {
  return client === undefined ? (
    <UnavailableView
      title="Agent inventory unavailable"
      reason="This CMA deployment does not offer the Agents list. Your Agents are still listed in the sidebar."
    />
  ) : (
    <AgentInventory
      client={client}
      organization={route.organization}
      shared={route.shared}
      personalStatus={route.status}
      onPersonalStatusChange={(status) =>
        onNavigate({ kind: 'inventory', status }, { replace: true })
      }
      onNavigate={(next) => {
        if (next.kind === 'inventory') onScope(scopeValue(next.organization, next.shared));
        onNavigate(next);
      }}
    />
  );
}
