import { AsyncStatus } from './ui/AsyncStatus';
import { Suspense, useContext, useState } from 'react';
import { useCmaClient, useCreationClient, useProfileViewsClient } from './api/context';
import type { User } from './auth/types';
import type { BotRoute } from './bots/BotPage';
import { lazyRoute } from './routing/lazyRoute';
import type { AppRoute } from './routing/routes';
import type { CmaWebClient } from './api/client';
import { UnavailableView } from './ConsoleViews';
import { QueryIdentity } from './data/queryIdentity';

export function canManageBots(user: User, client: CmaWebClient): boolean {
  return (
    !user.visitor && user.capabilities.includes('manage_own_bots') && client.botViews !== undefined
  );
}

const BotPage = lazyRoute(() =>
  import('./bots/BotPage').then((module) => ({ default: module.BotPage })),
);
export function isBotRoute(route: AppRoute): route is BotRoute {
  return ['bots', 'bot', 'bot_new'].includes(route.kind);
}
export function BotManagement({
  user,
  route,
  onNavigate,
}: {
  readonly user: User;
  readonly route: BotRoute;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const client = useCmaClient();
  const profiles = useCreationClient();
  const profileViews = useProfileViewsClient();
  const { epoch } = useContext(QueryIdentity);
  const [scope, setScope] = useState({ client, viewer: user.id, generation: 0 });
  if (scope.client !== client || scope.viewer !== user.id)
    setScope({ client, viewer: user.id, generation: scope.generation + 1 });
  if (
    user.visitor ||
    !user.capabilities.includes('manage_own_bots') ||
    client.botViews === undefined
  )
    return (
      <UnavailableView
        title="Bot management unavailable"
        reason="Ask your CMA administrator if you need access to manage Bots."
      />
    );
  const loading = (
    <section className="console__empty">
      <AsyncStatus as="span" kind="loading" message="Loading Bots" />
    </section>
  );
  return (
    <Suspense fallback={loading}>
      <BotPage
        key={JSON.stringify([epoch, scope.generation])}
        client={client.botViews}
        viewer={user.id}
        viewerLabel={user.email ?? user.displayName ?? user.handle}
        profiles={profiles}
        agentProfiles={
          user.capabilities.includes('manage_own_profiles') ? profileViews?.agent : undefined
        }
        route={route}
        onNavigate={onNavigate}
      />
    </Suspense>
  );
}
