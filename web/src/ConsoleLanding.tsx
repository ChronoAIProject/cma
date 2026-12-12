import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { consoleCreationAccess } from './ConsoleCreationAccess';
import { useTaskCreationSupport } from './create/useTaskCreationSupport';
import { useTaskExperience } from './taskExperience';
import type { TaskHomeChecks } from './create/TaskHome.types';
import type { CmaWebClient } from './api/client';
import { resourceScopeId } from './data/sourceIdentity';
import type { User } from './auth/types';
import type { AppRoute } from './routing/routes';
import { RouteLoading } from './routing/RouteBoundary';
import { TaskHome } from './create/TaskHome';
import { WelcomeView } from './ConsoleViews';
import type { TaskHomeOverview } from './create/TaskHomeLayout';

type SupportSource = {
  readonly client: CmaWebClient;
  readonly authEpoch: number;
  readonly viewer: string;
};
type SupportReceipt = {
  readonly source: SupportSource;
  readonly support: TaskHomeChecks['support'];
};

function TaskHomeSupportReader({
  source,
  publish,
}: {
  readonly source: SupportSource;
  readonly publish: (receipt: SupportReceipt) => void;
}) {
  const { supported, repositorySupported } = useTaskCreationSupport(source.client);
  useEffect(() => {
    publish({ source, support: { supported, repositorySupported } });
  }, [publish, repositorySupported, source, supported]);
  return null;
}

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
  // Remount only the reader on authority changes and keep the entry's focus.
  const source = useMemo(
    () => (checkLanding ? { client, authEpoch, viewer: user.id } : undefined),
    [authEpoch, checkLanding, client, user.id],
  );
  const [supportReceipt, setSupportReceipt] = useState<SupportReceipt>();
  const support =
    source && supportReceipt?.source === source
      ? supportReceipt.support
      : {
          supported: source?.client.readTaskCreationSupport ? undefined : false,
          repositorySupported: source?.client.readTaskRepositorySupport ? undefined : false,
        };
  const supportReader = source ? (
    <TaskHomeSupportReader
      key={resourceScopeId(source)}
      source={source}
      publish={setSupportReceipt}
    />
  ) : undefined;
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
    supportReader,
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

function InitialHome({
  pending,
  children,
}: {
  readonly pending: boolean;
  readonly children: ReactNode;
}) {
  const [visible, setVisible] = useState(!pending);
  if (!visible && !pending) setVisible(true);
  return visible ? children : <RouteLoading label="Loading Home" />;
}

export function ConsoleLanding({
  client,
  user,
  route,
  canCreate,
  checks,
  supportReader,
  onCloseManual,
  onCreated,
  home,
}: {
  readonly client: CmaWebClient;
  readonly user: User;
  readonly route: AppRoute;
  readonly canCreate: boolean;
  readonly checks?: TaskHomeChecks;
  readonly supportReader?: ReactNode;
  readonly onCloseManual?: () => void;
  readonly onCreated: (route: AppRoute) => void;
  readonly home?: TaskHomeOverview;
}) {
  const isHome = route.kind === 'home' || route.kind === 'agent_manager';
  const pending =
    home?.navigation?.status === 'loading' ||
    (checks !== undefined &&
      (checks.support.supported === undefined || checks.support.repositorySupported === undefined));
  return isHome && canCreate ? (
    <>
      {supportReader}
      <InitialHome
        key={JSON.stringify([resourceScopeId(client), user.id, home?.authEpoch, home?.scope])}
        pending={pending}
      >
        <TaskHome
          client={client}
          viewerId={user.id}
          canCreateSandbox={user.capabilities.includes('create_sandbox')}
          onCreated={onCreated}
          home={home}
          checks={checks}
          onCloseManual={onCloseManual}
        />
      </InitialHome>
    </>
  ) : (
    <WelcomeView heading={isHome ? 'Welcome to CMA' : route.kind.replaceAll('_', ' ')} />
  );
}
