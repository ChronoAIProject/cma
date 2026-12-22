import { useContext, useState } from 'react';
import { AgentInventory, readInventoryView, type InventoryView } from './resources/AgentInventory';
import { UnavailableView } from './ConsoleViews';
import { useResourceAuthority } from './data/resourceQuery';
import type { ResourceViewsClient } from './resources/client';
import {
  readInventoryVisit,
  rememberInventoryVisit,
  inventoryEntry,
  inventoryOwner,
} from './routing/inventoryVisit';
import { RouteNavigationContext } from './routing/RouteNavigation';
import { routePath, type AppRoute, type AppRouter } from './routing/routes';
import { scopeValue } from './resources/scope';

type InventoryRoute = Extract<AppRoute, { kind: 'inventory' }>;

export function ConsoleInventory({
  client,
  route,
  onScope,
  onNavigate,
}: {
  readonly client: ResourceViewsClient | undefined;
  readonly route: InventoryRoute;
  readonly onScope: (scope: string) => void;
  readonly onNavigate: AppRouter['navigate'];
}) {
  const path = routePath(route);
  const navigation = useContext(RouteNavigationContext);
  const foreground = !navigation || navigation.path === path;
  const { subject, epoch, enabled, session } = useResourceAuthority();
  const owner = inventoryOwner(subject);
  const [retained, setRetained] = useState<{
    route: InventoryRoute;
    subject: string | undefined;
    epoch: number;
    owner: typeof owner;
    entry: ReturnType<typeof inventoryEntry>;
    initial: InventoryView;
  }>();
  const current =
    retained?.route === route &&
    retained.subject === subject &&
    retained.epoch === epoch &&
    retained.owner?.owner === owner?.owner &&
    retained.owner?.signOutNotice === owner?.signOutNotice
      ? retained
      : undefined;
  if (!current && foreground && enabled)
    setRetained({
      route,
      subject,
      epoch,
      owner,
      entry: inventoryEntry(path),
      initial: readInventoryView(owner && readInventoryVisit(route.initialVisit, path, owner)),
    });

  if (client === undefined)
    return (
      <UnavailableView
        title="Agent inventory unavailable"
        reason="This CMA deployment does not offer the Agents list. Your Agents are still listed in the sidebar."
      />
    );
  if (!foreground && (!current || !enabled)) return null;
  return (
    <AgentInventory
      client={client}
      organization={route.organization}
      shared={route.shared}
      initialView={current?.initial}
      onViewChange={(selection) => {
        if (!current || !foreground || !enabled || session?.aborted || !owner) return;
        const entry = current.entry ?? inventoryEntry(path);
        if (entry === undefined) return;
        if (current.entry === undefined) setRetained({ ...current, entry });
        rememberInventoryVisit({ path, entry, scope: owner, selection });
      }}
      onNavigate={(next) => {
        onNavigate(
          next,
          next.kind === 'inventory'
            ? { onCommit: () => onScope(scopeValue(next.organization, next.shared)) }
            : undefined,
        );
      }}
    />
  );
}
