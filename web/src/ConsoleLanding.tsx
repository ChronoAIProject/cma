import { useState } from 'react';
import { consoleCreationAccess } from './ConsoleCreationAccess';
import { useTaskCreationSupport } from './create/useTaskCreationSupport';
import { useTaskExperience } from './taskExperience';
import type { TaskHomeChecks } from './create/TaskHome.types';
import { unavailableClient, type CmaWebClient } from './api/client';
import type { User } from './auth/types';
import type { AppRoute } from './routing/routes';
import { TaskHome } from './create/TaskHome';
import { WelcomeView } from './ConsoleViews';
import type { TaskHomeOverview } from './create/TaskHomeLayout';

export function useHomeAgentEntry({
  client,
  user,
  authEpoch,
  navigationScope,
  scopeReady,
  accessUncertain,
  isHome = true,
  onCreate,
}: {
  readonly client: CmaWebClient;
  readonly user: User;
  readonly authEpoch: number;
  readonly navigationScope: string;
  readonly scopeReady: boolean;
  readonly accessUncertain: boolean;
  readonly isHome?: boolean;
  readonly onCreate?: () => void;
}) {
  const access = consoleCreationAccess(
    user,
    navigationScope,
    scopeReady,
    accessUncertain,
    Boolean(onCreate),
  );
  const checkLanding = isHome && access.canCreateInScope && !accessUncertain;
  const policy = useTaskExperience(client, checkLanding ? user.id : undefined);
  const support = useTaskCreationSupport(access.canStartNewAgent ? client : unavailableClient);
  const [manual, setManual] = useState<{
    client: CmaWebClient;
    authEpoch: number;
    viewer: string;
  }>();
  const canCreateSandbox = user.capabilities.includes('create_sandbox');
  // When there is no landing capability reader, the existing entry opens Home.
  // The landing composer still owns submission permission in that case.
  const navigationOnly = !isHome || (!client.taskExperience && !client.readTaskCreationSupport);
  const checking =
    !scopeReady ||
    accessUncertain ||
    (checkLanding &&
      !navigationOnly &&
      (!policy.settled || (policy.task_home_admission && support.supported === undefined)));
  const manualAllowed =
    checkLanding &&
    policy.settled &&
    !policy.task_home_admission &&
    canCreateSandbox &&
    client.createAgentLifecycle !== undefined;
  const ready =
    access.canCreateInScope &&
    !checking &&
    (navigationOnly ||
      (canCreateSandbox &&
        (manualAllowed || (policy.task_home_admission && support.supported === true))));
  const manualVisible =
    ready &&
    manualAllowed &&
    manual?.client === client &&
    manual.authEpoch === authEpoch &&
    manual.viewer === user.id;
  if (manual && !manualVisible) setManual(undefined);
  return {
    permissions: access.permissions,
    canCreate: access.canCreateInScope,
    checks: { policy, support },
    onCloseManual: manualVisible ? () => setManual(undefined) : undefined,
    newAgent: access.canStartNewAgent
      ? {
          checking,
          unavailableReason:
            checking || ready
              ? undefined
              : (access.newAgentUnavailable ??
                (client.taskExperience && !policy.confirmed && !manualAllowed
                  ? 'CMA could not verify your access.'
                  : 'You can’t create agents here.')),
          onCreate: () => {
            if (!ready) return;
            if (manualAllowed) setManual({ client, authEpoch, viewer: user.id });
            onCreate?.();
          },
        }
      : undefined,
  };
}

export function ConsoleLanding({
  client,
  user,
  route,
  canCreate,
  checks,
  onCloseManual,
  onCreated,
  home,
}: {
  readonly client: CmaWebClient;
  readonly user: User;
  readonly route: AppRoute;
  readonly canCreate: boolean;
  readonly checks?: TaskHomeChecks;
  readonly onCloseManual?: () => void;
  readonly onCreated: (route: AppRoute) => void;
  readonly home?: TaskHomeOverview;
}) {
  const isHome = route.kind === 'home' || route.kind === 'agent_manager';
  return isHome && canCreate ? (
    <TaskHome
      client={client}
      viewerId={user.id}
      canCreateSandbox={user.capabilities.includes('create_sandbox')}
      onCreated={onCreated}
      home={home}
      checks={checks}
      onCloseManual={onCloseManual}
    />
  ) : (
    <WelcomeView heading={isHome ? 'Welcome to CMA' : route.kind.replaceAll('_', ' ')} />
  );
}
