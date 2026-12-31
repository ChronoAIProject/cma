import { useContext, useState } from 'react';
import { AgentInventory, readInventoryView, type InventoryView } from './resources/AgentInventory';
import { UnavailableView } from './ui/UnavailableView';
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
    recovery: ReturnType<typeof tabRecoveryScope>;
    view: InventoryView;
  }>();
  const current =
    retained?.route === route &&
    retained.subject === subject &&
    retained.epoch === epoch &&
    (recovery === undefined ||
      (retained.recovery?.signOutNotice === recovery.signOutNotice &&
        (recovery.owner === null || recovery.owner === (retained.recovery?.owner ?? subject))))
      ? retained
      : undefined;
  if (!current && foreground && enabled && !pendingEntry)
    setRetained({
      route,
      subject,
      epoch,
      recovery,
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
            if (!enabled || session?.aborted || !arrival?.active || !arrival.entry) return;
            const scope = inventoryOwner(subject);
            if (
              !scope ||
              scope.owner !== (current.recovery?.owner ?? subject) ||
              scope.signOutNotice !== current.recovery?.signOutNotice
            )
              return;
            rememberInventoryVisit({ path, entry: arrival.entry, scope, selection: view });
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
