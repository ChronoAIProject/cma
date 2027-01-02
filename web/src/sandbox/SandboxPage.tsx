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
import { accessRequests, AgentAccessError, validAccessServices } from '../agent/accessRequests';
import { useCommand } from '../data/command';
import { detailReadSource } from '../api/detailReads';
import { sandboxLifecycleRead } from '../data/resourceAccess';
import { useResourceAuthority } from '../data/resourceQuery';
import {
  useReadRuntime,
  watchRead,
  type PendingReadActivity,
  type ReadObservation,
  type ReadSubscription,
  useScheduledRead,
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
  const actionsFocus = useContext(SandboxActionsAnchor);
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
  const renewal = useRef<{ scope: typeof pollScope; request: string; key: string } | undefined>(
    undefined,
  );
  const [approvalResult, setApprovalResult] = useState<{
    scope: typeof pollScope;
    request: string;
    pending: boolean;
    error: boolean;
    accepted?: { id: string; agent: string };
  }>();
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
    if (
      sandbox.credentialRenewalRequiresApproval !== true &&
      renewal.current?.scope === pollScope
    ) {
      renewal.current = undefined;
      setApprovalResult((previous) => (previous?.scope === pollScope ? undefined : previous));
    }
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
  const renewTools = useCommand({
    send: (input: { agent: string; services: readonly string[] }, { signal, idempotencyKey }) =>
      accessRequests.replace(input.agent, input.services, input.services, idempotencyKey, signal),
  });
  const acceptedApproval =
    approvalResult?.scope === pollScope ? approvalResult.accepted : undefined;
  const approvalRead = useScheduledRead({
    identity: [
      pollScope.viewerId ?? null,
      pollScope.epoch,
      'manager',
      'agent',
      acceptedApproval?.agent ?? sandboxId,
      'renew-sandbox-tools',
      acceptedApproval?.id ?? null,
    ],
    resourceClass: 'operation',
    activity: 'pending',
    enabled: canObserve && acceptedApproval !== undefined,
    read: async (signal) => {
      if (!acceptedApproval) return { value: undefined };
      const requests = await accessRequests.list(acceptedApproval.agent, signal);
      signal.throwIfAborted();
      const value = requests.find(({ id }) => id === acceptedApproval.id);
      const terminal =
        value?.status === 'succeeded' || value?.status === 'failed' || value?.status === 'denied';
      return { value, ...(terminal ? { recovery: { kind: 'settled' } as const } : {}) };
    },
  });
  const approvalStatus =
    approvalRead.observation.kind === 'ready'
      ? approvalRead.observation.result.value?.status
      : undefined;
  useEffect(() => {
    if (approvalStatus === 'succeeded') poll.current?.refresh('mutation');
  }, [approvalStatus]);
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
  const approvalAgent = sandbox.credentialRenewalAgentId;
  const approvedServices = sandbox.nyxidServices;
  const approvalRequest = JSON.stringify([approvalAgent, approvedServices]);
  const shownApproval =
    approvalResult?.scope === pollScope &&
    (approvalResult.request === approvalRequest ||
      (approvalAgent === undefined && approvalResult.accepted !== undefined))
      ? approvalResult
      : undefined;
  const approveAgain = async () => {
    if (!ownerView || stale || !approvalAgent || !validAccessServices(approvedServices)) return;
    if (
      approvalStatus === 'failed' ||
      approvalStatus === 'denied' ||
      renewal.current?.scope !== pollScope ||
      renewal.current.request !== approvalRequest
    ) {
      renewal.current = { scope: pollScope, request: approvalRequest, key: crypto.randomUUID() };
    }
    const attempt = renewal.current;
    setApprovalResult({ scope: pollScope, request: approvalRequest, pending: true, error: false });
    try {
      const result = await renewTools.run(
        { agent: approvalAgent, services: approvedServices },
        attempt.key,
      );
      if (renewal.current === attempt) {
        setApprovalResult({
          scope: pollScope,
          request: approvalRequest,
          pending: true,
          error: false,
          accepted: { id: result.id, agent: approvalAgent },
        });
        poll.current?.refresh('mutation');
      }
    } catch (error) {
      if (renewal.current === attempt) {
        if (error instanceof AgentAccessError && error.status < 500 && error.status !== 429)
          renewal.current = undefined;
        setApprovalResult({
          scope: pollScope,
          request: approvalRequest,
          pending: false,
          error: true,
        });
      }
    }
  };
  const alerts = (
    <SandboxAlerts
      sandbox={sandbox}
      pollError={pollError}
      stale={stale}
      heading={headingRef}
      approval={{
        canSubmit:
          ownerView && approvalAgent !== undefined && validAccessServices(approvedServices),
        pending:
          renewTools.isPending ||
          (shownApproval?.pending === true &&
            approvalStatus !== 'failed' &&
            approvalStatus !== 'denied'),
        error:
          shownApproval?.error === true ||
          approvalRead.observation.kind === 'error' ||
          approvalStatus === 'failed' ||
          approvalStatus === 'denied',
        run: () => {
          void approveAgain();
        },
      }}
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
              anchorRef={actionsFocus?.attach ?? localActionsAnchor}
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
                    actionsFocus?.getReturnFocus ?? (() => localActionsAnchor.current),
                  );
                else if (id === 'sharing') setSharingFor(sharingClient);
                else if (id === 'machine') selectTab('machine');
              }}
            />
          </>
        }
      >
        {pauseTimedOut || sandbox.credentialRenewalRequiresApproval === true ? alerts : null}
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
        {pauseTimedOut || sandbox.credentialRenewalRequiresApproval === true ? null : alerts}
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
            onAccepted={() => setRetry((value) => value + 1)}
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
