import { useContext, useState } from 'react';
import { AgentInventory, readInventoryView, type InventoryView } from './resources/AgentInventory';
import { UnavailableView } from './ConsoleViews';
import { useResourceAuthority } from './data/resourceQuery';
import type { ResourceViewsClient } from './resources/client';
import {
  rememberInventoryVisit,
  inventoryEntry,
  inventoryOwner,
  inventoryArrival,
  readCurrentInventoryVisit,
} from './routing/inventoryVisit';
import { RouteNavigationContext } from './routing/RouteNavigation';
import { routePath, type AppRoute, type AppRouter } from './routing/routes';
import { scopeValue } from './resources/scope';
import { tabRecoveryScope } from './state/recoveryScope';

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
  const recovery = tabRecoveryScope();
  const owner = recovery && inventoryOwner(subject, recovery);
  const arrival = inventoryArrival(route);
  const pendingEntry =
    foreground &&
    arrival !== undefined &&
    (!arrival.active ||
      (window.location.pathname === path &&
        (!arrival.entry || arrival.entry !== inventoryEntry(path))));
  const [retained, setRetained] = useState<{
    route: InventoryRoute;
    subject: string | undefined;
    epoch: number;
    signOutNotice: string | null | undefined;
    view: InventoryView;
  }>();
  const current =
    retained?.route === route &&
    retained.subject === subject &&
    retained.epoch === epoch &&
    retained.signOutNotice === recovery?.signOutNotice
      ? retained
      : undefined;
  if (!current && foreground && enabled && !pendingEntry)
    setRetained({
      route,
      subject,
      epoch,
      signOutNotice: recovery?.signOutNotice,
      view: readInventoryView(owner && readCurrentInventoryVisit(path, arrival, owner)),
    });

  if (client === undefined)
    return (
      <UnavailableView
        title="Agent inventory unavailable"
        reason="This CMA deployment does not offer the Agents list. Your Agents are still listed in the sidebar."
      />
    );
  if (!current && (!foreground || pendingEntry)) return null;
  return (
    <AgentInventory
      client={client}
      organization={route.organization}
      shared={route.shared}
      visit={
        current && {
          view: current.view,
          arrival: arrival?.sequence,
          onChange: (view) => {
            if (!foreground) return;
            setRetained({ ...current, view });
            if (enabled && !session?.aborted && owner && arrival?.active && arrival.entry)
              rememberInventoryVisit({ path, entry: arrival.entry, scope: owner, selection: view });
          },
        }
      }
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
