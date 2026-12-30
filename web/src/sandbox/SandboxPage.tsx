import pageStyles from './SandboxPage.module.css';
import {
  useCallback,
  useContext,
  useEffect,
  useEffectEvent,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { SandboxFundingNotice } from '../usage/SandboxFundingNotice';
import { useSandboxFunding } from '../data/sandboxStanding';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import { sandboxLifecycleRead } from '../data/resourceAccess';
import { useResourceAuthority } from '../data/resourceQuery';
import {
  useReadRuntime,
  watchRead,
  type PendingReadActivity,
  type ReadObservation,
  type ReadSubscription,
} from '../data/readScheduler';
import type { SandboxDetail } from '../api/types';
import type { AppRoute } from '../routing/routes';
import { PageShell } from '../ui/PageShell';
import { renderSandboxPagePlaceholder } from '../resources/SandboxAccessPage';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { Button } from '../ui/Button';
import { IconPauseOutline16, IconPlayOutline16 } from '../ui/icons';
import { MoreActions } from '../ui/MoreActions';
import { SandboxActionsAnchor } from './SandboxActionsAnchor';
import { sandboxCreateReason, sandboxHeaderMenu } from './sandboxHeaderActions';
import {
  canResumeSandbox,
  sandboxLifecycleAction,
  sandboxPauseWaitExceeded,
  sandboxTone,
} from './lifecycle';
import { environmentActivityLabel } from '../vocabulary/sandboxProgress';
import { Badge } from '../ui/Badge';
import { SandboxRuntimeUpdate } from './SandboxRuntimeUpdate';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import { SandboxRetainedRecovery } from './SandboxRetainedRecovery';
import { NewWorkspaceResult } from './NewWorkspaceResult';
import { SandboxAlerts } from './SandboxAlerts';
import { SandboxSections } from './SandboxSections';
import { environmentDate, environmentName } from './environmentDisplay';
import { useSandboxPageNavigation } from './useSandboxPageNavigation';
import { SandboxRuntimeAccess } from './SandboxRuntimeDisclosure';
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
  accessRetry,
}: {
  readonly client: CmaWebClient;
  readonly sandboxId: string;
  readonly revision: number;
  readonly permissions: TreePermissions;
  readonly busy: boolean;
  readonly lifecycleBusy?: boolean;
  readonly onAction: (
    action: TreeAction,
    eligibility?: AbortSignal,
    getReturnFocus?: () => HTMLElement | null,
  ) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly viewerId?: string;
  readonly accessUncertain?: boolean;
  readonly accessRetry?: ReactNode;
}) {
  const funding = useSandboxFunding();
  const busy = submitting || lifecycleBusy;
  const runtimeAccess = useContext(SandboxRuntimeAccess);
  const views = useOwnerViews();
  const runtimeReads = useReadRuntime();
  const authority = useResourceAuthority();
  const [retry, setRetry] = useState(0);
  const refresh = () => setRetry((value) => value + 1);
  const pollScope = useMemo(
    () => ({ client, sandboxId, viewerId, epoch: authority.epoch, subject: authority.subject }),
    [client, sandboxId, viewerId, authority.epoch, authority.subject],
  );
  const request = useMemo(
    () => ({ pollScope, revision, retry, views }),
    [pollScope, revision, retry, views],
  );
  const poll = useRef<ReadSubscription<SandboxDetail>>(undefined);
  const interest = useRef<{ scope: typeof pollScope; attempt: PendingReadActivity }>(undefined);
  const observePending = useCallback(
    (attempt: PendingReadActivity) => {
      const current = { scope: pollScope, attempt };
      interest.current = current;
      poll.current?.resume();
      return () => {
        if (interest.current !== current) return;
        interest.current = undefined;
        poll.current?.resume();
      };
    },
    [pollScope],
  );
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
  const sandboxOwner = state.status === 'ready' ? state.sandbox.owner : undefined;
  const ownerView = viewerId !== undefined && sandboxOwner === viewerId;
  const ownerFunding = ownerView ? funding : undefined;
  const ownerMismatch = viewerId !== undefined && sandboxOwner !== undefined && !ownerView;
  const observedRevision = runtimeAccess?.revision;
  const awaitingRevision =
    state.status === 'ready' &&
    observedRevision !== undefined &&
    observedRevision > state.sandbox.revision;
  const revalidating = stored?.request !== request || accessUncertain;
  const stale = pollError || revalidating || awaitingRevision || ownerMismatch;
  const canResume = canResumeSandbox(state.status === 'ready' ? state.sandbox : undefined, {
    stale,
    permitted: permissions.pauseSandbox,
    fundingBlocked: ownerFunding?.blocked === true,
  });
  const [resumeCheck, setResumeCheck] = useState<{
    request: typeof request;
    controller: AbortController;
  }>();
  useLayoutEffect(() => {
    if (!canResume || resumeCheck?.request !== request) resumeCheck?.controller.abort();
    return () => resumeCheck?.controller.abort();
  }, [canResume, request, resumeCheck]);
  const runtimePanel = useRef<HTMLDivElement>(null);
  const localActionsAnchor = useRef<HTMLButtonElement>(null);
  const moreActions = useContext(SandboxActionsAnchor) ?? localActionsAnchor;
  const sharingClient = stale ? undefined : client.resourceViews;
  const sharingAllowed = useSharingAllowed(sharingClient, { kind: 'sandbox', id: sandboxId });
  // Opened for one client, so a changed or withdrawn client closes the dialog.
  const [sharingFor, setSharingFor] = useState<ResourceViewsClient>();
  const [connectedFor, setConnectedFor] = useState<typeof pollScope>();
  const lifecycleReasonId = useId();
  const disclosure = runtimeAccess?.disclosure;
  const {
    heading: headingRef,
    progress,
    workspaces,
    tab,
    selectTab,
    viewProgress,
  } = useSandboxPageNavigation(
    sandboxId,
    state.status,
    state.status === 'ready'
      ? { ...state.sandbox, name: environmentName(state.sandbox.name, sandboxId) }
      : undefined,
    disclosure,
    !stale && state.status === 'ready' && state.sandbox.owner === viewerId,
  );
  const publish = useEffectEvent((observation: ReadObservation<SandboxDetail>) => {
    if (observation.kind === 'pending') return;
    if (observation.kind === 'error') {
      if (!observation.transient && !observation.superseded) views?.forgetSandbox(sandboxId);
      setStored((previous) => {
        const current = previous?.request.pollScope === pollScope ? previous.state : undefined;
        return {
          request,
          pollError: true,
          state:
            (observation.transient || observation.superseded) && current?.status === 'ready'
              ? current
              : observation.transient && retained !== undefined
                ? { status: 'ready', ...retained }
                : { status: 'error' },
        };
      });
      return;
    }
    if (observation.refreshing || observation.result.observedAt === undefined) return;
    const sandbox = observation.result.value;
    if (viewerId !== undefined && sandbox.owner !== undefined && sandbox.owner !== viewerId) {
      views?.forgetSandbox(sandboxId);
      setStored({ request, state: { status: 'error' }, pollError: true });
      return;
    }
    if (accessUncertain && sandbox.owner !== viewerId) return;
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
  const canObserve = authority.enabled && (!accessUncertain || retained !== undefined);
  useEffect(() => {
    if (!canObserve) return;
    const read = watchRead(
      runtimeReads,
      {
        ...sandboxLifecycleRead({
          client: pollScope.client,
          sandboxId: pollScope.sandboxId,
          viewer: pollScope.subject ?? pollScope.viewerId ?? null,
          epoch: pollScope.epoch,
          enabled: true,
          receiptRevision: () =>
            accepted.current?.scope === pollScope ? accepted.current.revision : undefined,
        }),
        forgetOnDispose: true,
        pendingActivity: () =>
          interest.current?.scope === pollScope && !document.hidden
            ? interest.current.attempt
            : undefined,
      },
      publish,
    );
    poll.current = read;
    return () => {
      poll.current = undefined;
      read.dispose();
    };
  }, [runtimeReads, pollScope, canObserve, authority.session]);
  const recheckRuntime = useEffectEvent(() => {
    if (awaitingRevision) poll.current?.refresh('event');
  });
  useEffect(() => {
    if (tab === 'machine' && canObserve) recheckRuntime();
  }, [observedRevision, tab, canObserve]);
  const latest = useRef(request);
  useEffect(() => {
    if (latest.current !== request && latest.current.pollScope === request.pollScope)
      poll.current?.refresh('mutation');
    latest.current = request;
  }, [request]);
  const loading = state.status === 'loading';
  const retryPlaceholder = () => poll.current?.refresh('user');
  if (state.status !== 'ready')
    return renderSandboxPagePlaceholder(
      loading,
      <Button variant="outline" size="responsive" disabled={loading} onClick={retryPlaceholder}>
        Try again
      </Button>,
    );
  const { sandbox } = state;
  const needsConnections = ownerView && connectedFor !== pollScope;
  const lifecycleAction = sandboxLifecycleAction(sandbox, pollError);
  const lifecycleAllowed =
    lifecycleAction.kind === 'revive_sandbox' ? canResume : lifecycleAction.allowed;
  // An explicit attempt keeps the connection UI while the Paused page observes its outcome.
  const resumeOwnsConnections =
    canResume || (resumeCheck?.request === request && (sandbox.status === 'paused' || busy));
  const verifyConnectionsOnOpen = needsConnections && !stale && !resumeOwnsConnections;
  const lifecycleReason = permissions.pauseSandbox ? lifecycleAction.reason : undefined;
  const pauseTimedOut = sandboxPauseWaitExceeded(sandbox) !== undefined;
  const alerts = (
    <SandboxAlerts
      sandbox={sandbox}
      pollError={pollError}
      stale={stale}
      heading={headingRef}
      onViewProgress={viewProgress}
    />
  );
  const actionContext = { busy: submitting, lifecycleBusy, stale, needsConnections };
  const created = environmentDate(sandbox.createdAt);
  const changeAlwaysOn = async (alwaysOn: boolean) => {
    const updated = await client.setSandboxAlwaysOn(sandboxId, alwaysOn, sandbox.revision, {
      idempotencyKey: `always-on:${sandboxId}:${Date.now()}`,
    });
    setStored((previous) =>
      previous?.request === request && previous.state.status === 'ready'
        ? { ...previous, state: { ...previous.state, sandbox: updated } }
        : previous,
    );
  };
  const runtime =
    ownerView && sandbox.runtimeUpdate !== undefined ? (
      <div ref={runtimePanel} tabIndex={-1}>
        <SandboxRuntimeUpdate
          client={client}
          sandboxId={sandboxId}
          ownerId={viewerId}
          epoch={pollScope.epoch}
          visible={tab === 'machine' && authority.enabled}
          observePending={observePending}
          observation={{ revision: sandbox.revision, observedAt: state.observedAt }}
          update={sandbox.runtimeUpdate}
          sandboxStatus={sandbox.status}
          sandboxLifecycle={sandbox.lifecycle}
          summaryRef={disclosure?.bind}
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
    <section className={pageStyles.environment}>
      <PageShell
        title={
          <span
            ref={(node) => {
              headingRef.current = node?.closest('h1') ?? null;
            }}
          >
            {environmentName(sandbox.name, sandbox.id)}
          </span>
        }
        description={
          <span className={pageStyles.identity}>
            <Badge tone={sandboxTone(sandbox)} live>
              {environmentActivityLabel(sandbox)}
            </Badge>
            {created ? <span>Created {created}</span> : null}
          </span>
        }
        actions={
          <>
            {accessRetry}
            {runtime !== undefined && sandboxHasParkedRuntimeUpdate(sandbox) ? (
              <Button
                variant="outline"
                size="responsive"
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
                size="responsive"
                variant="outline"
                icon={
                  lifecycleAction.kind === 'revive_sandbox' ? (
                    <IconPlayOutline16 />
                  ) : (
                    <IconPauseOutline16 />
                  )
                }
                disabled={busy || stale || !lifecycleAllowed}
                data-visible-pending={
                  lifecycleBusy || sandbox.status === 'pausing' || sandbox.status === 'reviving'
                    ? true
                    : undefined
                }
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
              anchorRef={moreActions}
              size="responsive"
              items={sandboxHeaderMenu(sandbox, permissions, actionContext, sharingAllowed)}
              onSelect={(id) => {
                if (id === 'new_agent')
                  onAction({ kind: 'new_agent', sandboxId, sandboxLabel: sandbox.name });
                else if (id === 'new_workspace') onAction({ kind: 'new_workspace', sandboxId });
                else if (id === 'delete_sandbox')
                  onAction(
                    { kind: 'delete_sandbox', sandboxId },
                    undefined,
                    () => moreActions.current,
                  );
                else if (id === 'sharing') setSharingFor(sharingClient);
                else if (id === 'machine') selectTab('machine');
              }}
            />
          </>
        }
      >
        {pauseTimedOut ? alerts : null}
        <NewWorkspaceResult sandboxId={sandboxId} onCreated={refresh} />
        <SandboxSections
          key={`${sandbox.id}:${sandbox.owner ?? ''}:${JSON.stringify(sandbox.profile)}`}
          client={client}
          sandbox={sandbox}
          owner={ownerView ? viewerId : undefined}
          observedAt={state.observedAt}
          permissions={permissions}
          busy={busy || stale}
          stale={stale}
          readEnabled={!accessUncertain}
          createReason={sandboxCreateReason(sandbox, actionContext)}
          runtime={runtime}
          selected={tab}
          progressRef={progress}
          workspacesRef={workspaces}
          onSelect={selectTab}
          onAction={onAction}
          onNavigate={onNavigate}
          onAlwaysOnChange={ownerView ? changeAlwaysOn : undefined}
        />
        {lifecycleReason === undefined ? null : <p id={lifecycleReasonId}>{lifecycleReason}</p>}
        {verifyConnectionsOnOpen ? (
          <ConnectionWizard
            target={{ type: 'sandbox', id: sandboxId }}
            presentation="dialog"
            passive
            expectedOwner={viewerId}
            onReady={() => setConnectedFor(pollScope)}
            onCancel={() => onNavigate({ kind: 'home' })}
          />
        ) : null}
        <SandboxFundingNotice
          funding={ownerFunding}
          paused={!stale && sandbox.status === 'paused'}
        />
        {pauseTimedOut ? null : alerts}
        {ownerView && client.inspectSandboxRecovery ? (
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
            onAccepted={refresh}
          />
        ) : null}
        {client.resourceViews === undefined ? null : (
          <SharingDialog
            key={sandboxId}
            client={client.resourceViews}
            target={{
              kind: 'sandbox',
              id: sandboxId,
              name: environmentName(sandbox.name, sandbox.id),
            }}
            open={sharingFor !== undefined && sharingFor === sharingClient}
            onClose={() => setSharingFor(undefined)}
          />
        )}
      </PageShell>
    </section>
  );
}
