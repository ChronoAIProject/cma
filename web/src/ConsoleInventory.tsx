import { useContext, useState } from 'react';
import { AgentInventory, readInventoryView, type InventoryView } from './resources/AgentInventory';
import { UnavailableView } from './ConsoleViews';
import { useResourceAuthority } from './data/resourceQuery';
import type { ResourceViewsClient } from './resources/client';
import { inventoryOwner } from './routing/inventoryVisit';
import { addressOf, currentAddress, keepVisitState } from './routing/navigation';
import { useVisitState } from './routing/useRouter';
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
  const [saved] = useVisitState('inventory', owner);
  const visit = addressOf(route)?.visit;
  const active = currentAddress().route === route;
  const pendingEntry = foreground && visit !== undefined && !active;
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
      view: readInventoryView(active ? saved : undefined),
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
          arrival: visit,
          onChange: (view) => {
            if (!foreground) return;
            setRetained({ ...current, view });
            if (!enabled || session?.aborted) return;
            // The account can change, or become readable again, without a new render.
            const scope = inventoryOwner(subject);
            if (
              scope &&
              scope.owner === (current.recovery?.owner ?? subject) &&
              scope.signOutNotice === current.recovery?.signOutNotice &&
              !keepVisitState('inventory', route, scope, view)
            )
              console.warn('Could not save the Agent inventory visit.');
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
