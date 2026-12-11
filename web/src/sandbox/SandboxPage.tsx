import {
  useEffect,
  useEffectEvent,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import {
  useReadRuntime,
  watchRead,
  type ReadObservation,
  type ReadSubscription,
} from '../data/readScheduler';
import type { SandboxDetail } from '../api/types';
import type { AppRoute } from '../routing/routes';
import { SandboxPageHeader, SandboxPlaceholderBody } from '../resources/SandboxAccessPage';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { Button } from '../ui/Button';
import { IconPauseOutline16, IconPlayOutline16 } from '../ui/icons';
import { MoreActions } from '../ui/MoreActions';
import { sandboxCreateReason, sandboxHeaderMenu } from './sandboxHeaderActions';
import { sandboxLifecycleAction, sandboxRefreshDelay, sandboxTone } from './lifecycle';
import { environmentActivityLabel } from '../vocabulary/sandboxProgress';
import { Badge } from '../ui/Badge';
import { SandboxRuntimeUpdate } from './SandboxRuntimeUpdate';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import { SandboxRetainedRecovery } from './SandboxRetainedRecovery';
import { SandboxAlerts } from './SandboxAlerts';
import { SandboxSections } from './SandboxSections';
import { useSandboxPageNavigation } from './useSandboxPageNavigation';
import './SandboxPage.css';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { SharingDialog, useSharingAllowed } from '../resources/SharingDialog';
import type { ResourceViewsClient } from '../resources/client';
import { useOwnerViews } from '../resources/retainedOwnerViews';

type State =
  | { status: 'loading' }
  | { status: 'error' }
  | { status: 'ready'; sandbox: SandboxDetail; observedAt: string };

export function SandboxPage({
  client,
  sandboxId,
  revision,
  permissions,
  busy: submitting,
  lifecycleBusy = false,
  onAction,
  onNavigate,
  viewerId,
  accessUncertain = false,
}: {
  readonly client: CmaWebClient;
  readonly sandboxId: string;
  readonly revision: number;
  readonly permissions: TreePermissions;
  readonly busy: boolean;
  readonly lifecycleBusy?: boolean;
  readonly onAction: (action: TreeAction, eligibility?: AbortSignal) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly viewerId?: string;
  readonly accessUncertain?: boolean;
}) {
  const busy = submitting || lifecycleBusy;
  const views = useOwnerViews();
  const runtimeReads = useReadRuntime();
  const authority = useResourceAuthority();
  const [retry, setRetry] = useState(0);
  const pollScope = useMemo(
    () => ({ client, sandboxId, viewerId, epoch: authority.epoch, subject: authority.subject }),
    [client, sandboxId, viewerId, authority.epoch, authority.subject],
  );
  const request = useMemo(
    () => ({ pollScope, revision, retry, views }),
    [pollScope, revision, retry, views],
  );
  const poll = useRef<ReadSubscription<SandboxDetail>>(undefined);
  const accepted = useRef<{ scope: typeof pollScope; revision: number }>(undefined);
  const [stored, setStored] = useState<{
    request: typeof request;
    state: State;
    pollError: boolean;
  }>();
  const retained =
    views?.client === detailReadSource(client) && views.viewerId === viewerId
      ? views.sandboxes.get(sandboxId)
      : undefined;
  const previous = stored?.request.pollScope === pollScope ? stored : undefined;
  const state: State =
    previous?.request === request
      ? previous.state
      : retained !== undefined
        ? { status: 'ready', ...retained }
        : previous?.state.status === 'ready'
          ? previous.state
          : { status: 'loading' };
  const pollError = previous?.pollError ?? false;
  const revalidating = stored?.request !== request || accessUncertain;
  const stale =
    pollError ||
    revalidating ||
    (state.status === 'ready' &&
      viewerId !== undefined &&
      state.sandbox.owner !== undefined &&
      state.sandbox.owner !== viewerId);
  const canResume =
    !stale &&
    permissions.pauseSandbox &&
    state.status === 'ready' &&
    state.sandbox.status === 'paused' &&
    state.sandbox.lifecycle?.revive.allowed === true;
  const [resumeCheck, setResumeCheck] = useState<{
    request: typeof request;
    controller: AbortController;
  }>();
  useLayoutEffect(() => {
    if (!canResume || resumeCheck?.request !== request) resumeCheck?.controller.abort();
    return () => resumeCheck?.controller.abort();
  }, [canResume, request, resumeCheck]);
  const runtimePanel = useRef<HTMLDivElement>(null);
  const sharingClient = stale ? undefined : client.resourceViews;
  const sharingAllowed = useSharingAllowed(sharingClient, { kind: 'sandbox', id: sandboxId });
  // Opened for one client, so a changed or withdrawn client closes the dialog.
  const [sharingFor, setSharingFor] = useState<ResourceViewsClient>();
  const [connectionScope, setConnectionScope] = useState<{
    client: CmaWebClient;
    sandboxId: string;
    viewerId?: string;
  }>();
  const connectionsReady =
    connectionScope?.client === client &&
    connectionScope?.sandboxId === sandboxId &&
    connectionScope?.viewerId === viewerId;
  const lifecycleReasonId = useId();
  const { heading, progress, workspaces, tab, selectTab, viewProgress } = useSandboxPageNavigation(
    sandboxId,
    state.status,
    state.status === 'ready' ? state.sandbox : undefined,
  );
  const publish = useEffectEvent((observation: ReadObservation<SandboxDetail>) => {
    if (observation.kind === 'pending') return;
    if (observation.kind === 'error') {
      const denied = [401, 403, 404, 410].some((status) => status === observation.httpStatus);
      if (denied) views?.forgetSandbox(sandboxId);
      setStored((previous) => {
        const current = previous?.request.pollScope === pollScope ? previous.state : undefined;
        return {
          request,
          pollError: true,
          state:
            !denied && current?.status === 'ready'
              ? current
              : !denied && retained !== undefined
                ? { status: 'ready', ...retained }
                : { status: 'error' },
        };
      });
      return;
    }
    if (observation.refreshing || observation.result.observedAt === undefined) return;
    const sandbox = observation.result.value;
    const value = {
      sandbox,
      observedAt: new Date(observation.result.observedAt).toISOString(),
    };
    if (
      views?.client === detailReadSource(client) &&
      sandbox.owner === views.viewerId &&
      !['retiring', 'retired'].includes(sandbox.status)
    ) {
      const cached = views.sandboxes.get(sandboxId);
      if (cached === undefined || cached.sandbox.revision <= sandbox.revision)
        views.sandboxes.put(sandboxId, value);
    } else views?.forgetSandbox(sandboxId);
    setStored((previous) =>
      previous?.request.pollScope === pollScope &&
      previous.state.status === 'ready' &&
      previous.state.sandbox.owner === sandbox.owner &&
      previous.state.sandbox.revision > sandbox.revision
        ? { ...previous, request, pollError: previous.pollError || previous.request !== request }
        : { request, state: { status: 'ready', ...value }, pollError: false },
    );
  });
  useEffect(() => {
    if (!authority.enabled || accessUncertain) return;
    const read = watchRead(
      runtimeReads,
      {
        identity: [
          pollScope.subject ?? pollScope.viewerId ?? null,
          pollScope.epoch,
          'manager',
          'sandbox',
          pollScope.sandboxId,
          'lifecycle',
          resourceScopeId(detailReadSource(pollScope.client)),
        ],
        resourceClass: 'lifecycle',
        activity: 'idle',
        enabled: true,
        forgetOnDispose: true,
        read: async (signal, _publish, previous) => {
          const sandbox = await pollScope.client.readSandbox(pollScope.sandboxId, { signal });
          signal.throwIfAborted();
          if (sandbox.id !== pollScope.sandboxId)
            throw new ApiError(409, 'Sandbox projection referred to another resource.');
          if (previous && sandbox.revision < previous.value.revision)
            throw new Error('Sandbox lifecycle revision moved backwards.');
          const childrenChanging = sandbox.workspaces.some(
            (workspace) => workspace.status === 'preparing' || workspace.status === 'removing',
          );
          const awaitingReceiptProjection =
            accepted.current?.scope === pollScope && sandbox.revision < accepted.current.revision;
          return {
            value: sandbox,
            observedAt: Date.now(),
            activity:
              awaitingReceiptProjection || sandboxRefreshDelay(sandbox, childrenChanging) < 5000
                ? 'pending'
                : undefined,
            refreshAt: sandboxHasParkedRuntimeUpdate(sandbox) ? Date.now() + 5000 : undefined,
          };
        },
      },
      publish,
    );
    poll.current = read;
    return () => {
      poll.current = undefined;
      read.dispose();
    };
  }, [runtimeReads, pollScope, authority.enabled, authority.session, accessUncertain]);
  const latest = useRef(request);
  useEffect(() => {
    if (latest.current !== request && latest.current.pollScope === request.pollScope)
      poll.current?.refresh('mutation');
    latest.current = request;
  }, [request]);
  if (state.status !== 'ready')
    return (
      <section className="sandbox-page" aria-busy={state.status === 'loading' || undefined}>
        <SandboxPageHeader
          heading={state.status === 'loading' ? 'Sandbox' : 'Sandbox unavailable'}
          headingRef={heading}
          onNavigate={onNavigate}
          actions={
            <Button
              disabled={state.status === 'loading'}
              onClick={() => poll.current?.refresh('user')}
            >
              Try again
            </Button>
          }
        />
        <SandboxPlaceholderBody
          pending={state.status === 'loading'}
          label="Loading Sandbox"
          message="The current environment status could not be checked."
        />
      </section>
    );
  const { sandbox } = state;
  const needsConnections =
    viewerId !== undefined && sandbox.owner === viewerId && !connectionsReady;
  const lifecycleAction = sandboxLifecycleAction(sandbox, pollError);
  const lifecycleAllowed =
    lifecycleAction.kind === 'revive_sandbox' ? canResume : lifecycleAction.allowed;
  // An explicit attempt keeps the connection UI while the Paused page observes its outcome.
  const resumeOwnsConnections =
    canResume || (resumeCheck?.request === request && (sandbox.status === 'paused' || busy));
  const verifyConnectionsOnOpen = needsConnections && !stale && !resumeOwnsConnections;
  const lifecycleReason = permissions.pauseSandbox ? lifecycleAction.reason : undefined;
  const actionContext = { busy: submitting, lifecycleBusy, stale, needsConnections };
  const childReason = sandboxCreateReason(sandbox, actionContext);
  const runtime =
    sandbox.runtimeUpdate !== undefined && viewerId !== undefined && sandbox.owner === viewerId ? (
      <div ref={runtimePanel} tabIndex={-1}>
        <SandboxRuntimeUpdate
          client={client}
          sandboxId={sandboxId}
          ownerId={viewerId}
          observation={{ revision: sandbox.revision, observedAt: state.observedAt }}
          update={sandbox.runtimeUpdate}
          sandboxStatus={sandbox.status}
          sandboxLifecycle={sandbox.lifecycle}
          technicalDetails="disclosure"
          stale={stale}
          busy={busy}
          onAccepted={(receipt) => {
            accepted.current = { scope: pollScope, revision: receipt.revision };
            const cached = views?.sandboxes.get(sandboxId);
            if (cached !== undefined && cached.sandbox.revision <= receipt.revision)
              views?.sandboxes.put(sandboxId, {
                ...cached,
                sandbox: { ...cached.sandbox, ...receipt },
              });
            setStored((previous) => {
              if (
                previous?.request !== request ||
                previous.state.status !== 'ready' ||
                previous.state.sandbox.owner !== viewerId ||
                previous.state.sandbox.revision > receipt.revision
              )
                return previous;
              return {
                ...previous,
                state: { ...previous.state, sandbox: { ...previous.state.sandbox, ...receipt } },
              };
            });
            poll.current?.refresh('mutation');
          }}
        />
      </div>
    ) : undefined;
  return (
    <section className="sandbox-page">
      <SandboxPageHeader
        heading={sandbox.name}
        onNavigate={onNavigate}
        headingRef={heading}
        badge={
          <Badge tone={sandboxTone(sandbox)} live>
            {environmentActivityLabel(sandbox)}
          </Badge>
        }
        meta={<span>Shared environment for your Agents</span>}
        actions={
          <>
            {runtime !== undefined && sandboxHasParkedRuntimeUpdate(sandbox) ? (
              <Button
                size="sm"
                onClick={() => {
                  selectTab('machine');
                  requestAnimationFrame(() => runtimePanel.current?.focus());
                }}
              >
                Review runtime update
              </Button>
            ) : null}
            {permissions.pauseSandbox ? (
              <Button
                size="sm"
                variant="outline"
                icon={
                  lifecycleAction.kind === 'revive_sandbox' ? (
                    <IconPlayOutline16 />
                  ) : (
                    <IconPauseOutline16 />
                  )
                }
                disabled={busy || stale || !lifecycleAllowed}
                title={lifecycleReason}
                aria-describedby={
                  lifecycleAction.reason === undefined ? undefined : lifecycleReasonId
                }
                onClick={() => {
                  if (lifecycleAction.kind === 'pause_sandbox') {
                    onAction({ kind: 'pause_sandbox', sandboxId });
                  } else {
                    const controller = new AbortController();
                    setResumeCheck({ request, controller });
                    onAction({ kind: 'revive_sandbox', sandboxId }, controller.signal);
                  }
                }}
              >
                {lifecycleAction.label}
              </Button>
            ) : null}
            <MoreActions
              items={sandboxHeaderMenu(sandbox, permissions, actionContext, sharingAllowed)}
              onSelect={(id) => {
                if (id === 'new_agent') onAction({ kind: 'new_agent', sandboxId });
                else if (id === 'new_workspace') onAction({ kind: 'new_workspace', sandboxId });
                else if (id === 'delete_sandbox') onAction({ kind: 'delete_sandbox', sandboxId });
                else if (id === 'sharing') setSharingFor(sharingClient);
                else if (id === 'machine') selectTab('machine');
              }}
            />
          </>
        }
      />
      {lifecycleReason === undefined ? null : (
        <span id={lifecycleReasonId} hidden>
          {lifecycleReason}
        </span>
      )}
      {verifyConnectionsOnOpen ? (
        <ConnectionWizard
          target={{ type: 'sandbox', id: sandboxId }}
          presentation="dialog"
          expectedOwner={viewerId}
          onReady={() => setConnectionScope({ client, sandboxId, viewerId })}
          onCancel={() => onNavigate({ kind: 'home' })}
        />
      ) : null}
      <SandboxAlerts
        sandbox={sandbox}
        pollError={pollError}
        stale={stale}
        heading={heading}
        onViewProgress={viewProgress}
      />
      {viewerId !== undefined && sandbox.owner === viewerId && client.inspectSandboxRecovery ? (
        <SandboxRetainedRecovery
          key={`${sandbox.id}:${viewerId}`}
          client={client}
          sandboxId={sandbox.id}
          ownerId={viewerId}
          revision={sandbox.revision}
          failed={sandbox.status === 'failed'}
          stale={stale}
          lifecycle={sandbox.lifecycle}
          disabled={busy || needsConnections}
          onAccepted={() => setRetry((value) => value + 1)}
        />
      ) : null}
      <SandboxSections
        key={`${sandbox.id}:${sandbox.owner ?? ''}:${JSON.stringify(sandbox.profile)}`}
        client={client}
        sandbox={sandbox}
        owner={viewerId !== undefined && sandbox.owner === viewerId ? viewerId : undefined}
        observedAt={state.observedAt}
        permissions={permissions}
        busy={busy || stale}
        stale={stale}
        readEnabled={!accessUncertain}
        createReason={childReason}
        runtime={runtime}
        selected={tab}
        progressRef={progress}
        workspacesRef={workspaces}
        onSelect={selectTab}
        onAction={onAction}
        onNavigate={onNavigate}
        onAlwaysOnChange={
          viewerId !== undefined && sandbox.owner === viewerId
            ? async (alwaysOn) => {
                if (state.status !== 'ready') return;
                const updated = await client.setSandboxAlwaysOn(
                  sandboxId,
                  alwaysOn,
                  state.sandbox.revision,
                  { idempotencyKey: `always-on:${sandboxId}:${Date.now()}` },
                );
                setStored((previous) =>
                  previous?.request === request && previous.state.status === 'ready'
                    ? { ...previous, state: { ...previous.state, sandbox: updated } }
                    : previous,
                );
              }
            : undefined
        }
      />
      {client.resourceViews === undefined ? null : (
        <SharingDialog
          key={sandboxId}
          client={client.resourceViews}
          target={{ kind: 'sandbox', id: sandboxId, name: sandbox.name }}
          open={sharingFor !== undefined && sharingFor === sharingClient}
          onClose={() => setSharingFor(undefined)}
        />
      )}
    </section>
  );
}
