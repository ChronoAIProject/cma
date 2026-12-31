import {
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import type { AccessObservation } from './auth/accessGate';
import { useTaskCreationSupport } from './create/useTaskCreationSupport';
import { useTaskExperience } from './taskExperience';
import type { TaskHomeChecks, TaskHomeProps } from './create/TaskHome.types';
import type { CmaWebClient } from './api/client';
import { resourceScopeId } from './data/sourceIdentity';
import type { User } from './auth/types';
import { accountCan, managerAccess } from './auth/accessPolicy';
import type { AppRoute } from './routing/routes';
import { RouteNavigationContext } from './routing/RouteNavigation';
import { recoverFocus } from './ui/plate';
import { WelcomeView } from './ConsoleViews';
import type { TaskHomeOverview } from './create/TaskHomeLayout';
import { lazyRoute } from './routing/lazyRoute';

const TaskHome = lazyRoute(() =>
  import('./create/TaskHome').then((module) => ({ default: module.TaskHome })),
);

type SupportSource = {
  readonly client: CmaWebClient;
  readonly authEpoch: number;
  readonly viewer: string;
};
type SupportReceipt = {
  readonly source: SupportSource;
  readonly support: TaskHomeChecks['support'];
};

function isHomePath(path: string) {
  return path === '/' || path === '/agent-manager';
}

type ComposerFocusRequest = {
  readonly scope: object;
  readonly originSequence: number;
  path: string;
  sequence: number;
  frame?: number;
  cancel: () => void;
};

function useComposerFocus(scope: object, allowed: boolean) {
  const navigation = useContext(RouteNavigationContext);
  const active = useRef<ComposerFocusRequest>(undefined);
  const [onComposerReady, setOnComposerReady] = useState<TaskHomeProps['onComposerReady']>();

  useLayoutEffect(() => () => active.current?.cancel(), []);
  useLayoutEffect(() => {
    const pending = active.current;
    if (!pending) return;
    if (!navigation || pending.scope !== scope || !allowed) {
      pending.cancel();
      return;
    }
    const { path, sequence } = navigation;
    const firstHop = pending.sequence === pending.originSequence;
    const nextHome =
      sequence === pending.sequence + 1 &&
      ((firstHop && (path === '/' || (!isHomePath(pending.path) && isHomePath(path)))) ||
        (pending.path === '/' && path === '/agent-manager'));
    if (sequence !== pending.sequence && !nextHome) {
      pending.cancel();
      return;
    }
    pending.path = path;
    pending.sequence = sequence;
  }, [allowed, navigation, scope]);

  function requestFocus() {
    active.current?.cancel();
    if (!navigation) return;
    const pending: ComposerFocusRequest = {
      scope,
      originSequence: navigation.sequence,
      path: navigation.path,
      sequence: navigation.sequence,
      cancel: () => {
        if (active.current === pending) active.current = undefined;
        if (pending.frame !== undefined) cancelAnimationFrame(pending.frame);
        document.removeEventListener('keydown', pending.cancel, true);
        document.removeEventListener('pointerdown', pending.cancel, true);
      },
    };
    active.current = pending;
    navigation.retainFocusOn({ kind: 'home' });
    // New input supersedes the explicit activation while Home is loading.
    document.addEventListener('keydown', pending.cancel, true);
    document.addEventListener('pointerdown', pending.cancel, true);
    setOnComposerReady(() => (target: HTMLTextAreaElement | null) => {
      if (pending.frame !== undefined) cancelAnimationFrame(pending.frame);
      if (!target || active.current !== pending) return;
      pending.frame = requestAnimationFrame(() => {
        if (active.current !== pending || !isHomePath(pending.path)) return;
        pending.cancel();
        if (target.isConnected) recoverFocus(target, { preventScroll: true });
      });
    });
  }

  return { requestFocus, onComposerReady, cancelFocus: () => active.current?.cancel() };
}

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
  scopeAccess,
  accessUncertain,
  taskUnavailable,
  isHome = true,
  onCreate,
}: {
  readonly client: CmaWebClient;
  readonly user: User;
  readonly authEpoch: number;
  readonly navigationScope: string;
  readonly scopeAccess: AccessObservation;
  readonly accessUncertain: boolean;
  readonly taskUnavailable?: boolean;
  readonly isHome?: boolean;
  readonly onCreate?: () => void;
}) {
  const access = managerAccess(
    user,
    { epoch: authEpoch, navigationScope, scopeAccess, accessUncertain },
    onCreate !== undefined,
  );
  const unavailableReason = taskUnavailable
    ? (access.newAgentRefusal ?? access.newAgentUnavailable)
    : access.newAgentUnavailable;
  const checkLanding = isHome && access.canCreateInScope;
  const policy = useTaskExperience(client, checkLanding ? user.id : undefined, {
    requireFreshAdmission: true,
  });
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
  const canCreateSandbox = accountCan(user, 'create_sandbox');
  // When there is no landing capability reader, the existing entry opens Home.
  // The landing composer still owns submission permission in that case.
  const navigationOnly = !isHome || (!client.taskExperience && !client.readTaskCreationSupport);
  const checking =
    access.checkingCreationAccess ||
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
  const focusScope = useMemo(
    () => ({ client, viewer: user.id, authEpoch, navigationScope }),
    [client, user.id, authEpoch, navigationScope],
  );
  const { requestFocus, onComposerReady, cancelFocus } = useComposerFocus(
    focusScope,
    access.canCreateInScope && !accessUncertain && !manualAllowed && (checking || ready),
  );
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
    onComposerReady,
    onCloseManual: manualVisible ? () => setManual(undefined) : undefined,
    newAgent: access.canStartNewAgent
      ? {
          checking,
          inlineGuidance: access.newAgentRefusal === undefined ? undefined : '',
          unavailableReason:
            checking || ready
              ? access.checkingCreationAccess
                ? access.newAgentUnavailable
                : undefined
              : (unavailableReason ??
                (client.taskExperience && !policy.confirmed && !manualAllowed
                  ? 'CMA could not verify your access.'
                  : 'You can’t create agents here.')),
          onCreate: () => {
            if (!ready) return;
            if (manualAllowed) {
              cancelFocus();
              setManual({ client, authEpoch, viewer: user.id });
            } else requestFocus();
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
  supportReader,
  onComposerReady,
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
  readonly onComposerReady?: (target: HTMLTextAreaElement | null) => void;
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
      <TaskHome
        key={JSON.stringify([resourceScopeId(client), user.id, home?.authEpoch, home?.scope])}
        initialReadsPending={pending}
        client={client}
        viewerId={user.id}
        canCreateSandbox={accountCan(user, 'create_sandbox')}
        onCreated={onCreated}
        home={home}
        checks={checks}
        onComposerReady={onComposerReady}
        onCloseManual={onCloseManual}
      />
    </>
  ) : (
    <WelcomeView heading={isHome ? 'Welcome to CMA' : route.kind.replaceAll('_', ' ')} />
  );
}
