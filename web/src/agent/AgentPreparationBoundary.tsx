import frame from '../preparation/PreparationFrame.module.css';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useRef, useState } from 'react';
import {
  AgentLifecycleFollowup,
  type LifecycleFollowupView,
} from '../create/AgentLifecycleFollowup';
import { lifecycleFailureMessage } from '../create/lifecycleFailure';
import { PreparationView } from '../preparation/PreparationView';
import { PreparationDraft } from '../preparation/PreparationDraft';
import { PreparationDraftRecovery } from '../preparation/PreparationDraftRecovery';
import { usePreparationDraft } from '../preparation/usePreparationDraft';
import { usePreparationTimestampFocus } from '../preparation/usePreparationTimestampFocus';
import { derivePreparationView } from '../preparation/preparationPresentation';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { Button } from '../ui/Button';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import { ActiveAgentSurface } from './ActiveAgentSurface';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { agentDisplayTitle } from './presentation';
import { setupEnvironmentRoute } from './setupEnvironment';
import { AgentCommandNotices } from './AgentSurfaceStates';
import { ProvisioningProgress } from '../sandbox/ProvisioningProgress';
import { agentProgress } from '../sandbox/progress';
import { FirstTaskFailureAlert } from './FirstTaskFailureAlert';
import {
  firstTaskNeedsExactOutcome,
  firstTaskTerminalObserved,
  matchesFirstTask,
} from './firstTaskEvidence';

export function AgentPreparationBoundary(props: AgentSurfaceProps) {
  const { lifecycleClient, viewerId, agentId } = props;
  if (!lifecycleClient || !viewerId) return <ActiveAgentSurface {...props} />;
  const { authEpoch } = props.firstSendContext ?? {};
  const authority = props.controller.setupAuthority;
  const validAuthority =
    props.accessAuthorized === true &&
    !props.accessUncertain &&
    authority?.scope.client === lifecycleClient &&
    authority.scope.viewerId === viewerId &&
    authority.scope.agentId === agentId &&
    authority.scope.authEpoch === authEpoch;
  return (
    <AgentLifecycleFollowup
      key={authEpoch}
      client={lifecycleClient}
      viewerId={viewerId}
      agentId={agentId}
      enabled={!props.accessUncertain}
      authorizedReadStartedAt={validAuthority ? authority.startedAt : undefined}
      render={(followup) => (
        <PreparationHost
          {...props}
          lifecycleClient={lifecycleClient}
          viewerId={viewerId}
          followup={followup}
        />
      )}
    />
  );
}

function PreparationHost(
  props: AgentSurfaceProps & {
    readonly lifecycleClient: NonNullable<AgentSurfaceProps['lifecycleClient']>;
    readonly viewerId: string;
    readonly followup: LifecycleFollowupView;
  },
) {
  const { lifecycleClient: client, viewerId, agentId, controller, followup, draft } = props;
  const [detailsOpen, setDetailsOpen] = useState(false);
  const { lifecycle, context } = followup;
  const { intent, operation } = lifecycle ?? {};
  const timeline = lifecycle?.timelineOperation;
  const pendingDraft = usePreparationDraft(
    client,
    intent
      ? {
          owner: viewerId,
          intentKey: intent.key,
          ...context,
        }
      : undefined,
  );
  const ready =
    controller.state.status === 'ready' && controller.state.detail.id === agentId
      ? controller.state
      : undefined;
  const detail = ready?.detail;
  const historyCoolingDown = useRetryCooldown(ready?.historyRetryAt);
  const authorized = props.accessAuthorized === true && !props.accessUncertain;
  const matched =
    intent?.agentId === agentId &&
    operation?.id === intent?.receipt?.id &&
    operation?.agent_id === agentId;
  const recordedOperation =
    intent?.agentId === agentId && timeline?.agent_id === agentId ? timeline : undefined;
  const first = detail?.firstMessage;
  const readyForInput = detail?.status === 'ready' || detail?.status === 'paused';
  const firstTaskFailed = readyForInput && first?.purpose === 'task' && first.state === 'failed';
  const recordedFirstTask =
    authorized &&
    first !== undefined &&
    (matchesFirstTask(ready?.recordedFirstTask, first) ||
      firstTaskTerminalObserved(first, ready?.conversation.turnOutcomes));
  const firstTaskUnconfirmed =
    first?.purpose === 'task' &&
    (first.state === 'queued' || firstTaskNeedsExactOutcome(first)) &&
    !recordedFirstTask;
  const hasHistory = Boolean(
    ready?.conversation.latestTurnId ||
    ready?.conversation.activeRunId ||
    ready?.conversation.messages.length,
  );
  const started =
    firstTaskFailed ||
    recordedFirstTask ||
    hasHistory ||
    detail?.status === 'working' ||
    (first?.purpose === 'task' &&
      (first.state === 'execution_observed' || first.state === 'completed'));
  const hasRequest = intent?.body.initial_message !== undefined || first?.purpose === 'task';
  const preparing =
    authorized &&
    detail !== undefined &&
    hasRequest &&
    !started &&
    (intent !== undefined || detail.status === 'starting' || first?.purpose === 'task');
  const [wasPreparing, setWasPreparing] = useState(false);
  const loading = controller.state.status === 'loading' || controller.state.status === 'idle';
  const checkingPreparation =
    !started &&
    (wasPreparing || hasRequest || detail?.status === 'starting') &&
    (loading || (!authorized && detail !== undefined));
  const holdPreparation = preparing || checkingPreparation;
  if (wasPreparing !== holdPreparation) setWasPreparing(holdPreparation);
  const preparationRef = usePreparationTimestampFocus(preparing, checkingPreparation);
  const preparationTitle = detail === undefined ? undefined : agentDisplayTitle(detail);
  useDocumentTitle(preparing ? preparationTitle : undefined, preparing ? 'task' : 'inherit');
  const clearAttempt = useRef<typeof operation>(undefined);
  useEffect(() => {
    if (!authorized || !detail || !matched || !operation || !lifecycle) return;
    const bound = pendingDraft.bind({
      operationId: operation.id,
      agentId,
      worktreeId: detail.worktree.id,
      workspaceId: detail.workspace.id,
      sandboxId: detail.sandbox.id,
    });
    if (
      bound &&
      operation.status === 'succeeded' &&
      !preparing &&
      clearAttempt.current !== operation
    ) {
      clearAttempt.current = operation;
      lifecycle.clear();
    }
  }, [authorized, detail, matched, operation, lifecycle, pendingDraft, preparing, agentId]);
  const failure = lifecycleFailureMessage(lifecycle?.failure, {
    label: 'Retry setup status',
    kind: 'status',
  });
  const opening = props.openingSetupOperation;
  const disclosure = props.setupDisclosure ?? { open: detailsOpen, setOpen: setDetailsOpen };
  if (opening && !props.accessUncertain) {
    const observed = recordedOperation?.id === opening.id ? recordedOperation : undefined;
    return (
      <section ref={preparationRef} className={`agent-surface agent-preparation ${frame.host}`}>
        <PreparationView
          framed
          composerHeight={props.openingComposerHeight}
          model={derivePreparationView({
            receipt: { id: opening.id },
            operation: observed ?? (failure ? undefined : opening),
            agentId: opening.agent_id,
            readError: failure,
          })}
          motion={{
            client,
            viewerId,
            ...props.firstSendContext,
            requestKey: intent?.key ?? opening.id,
            agentId: opening.agent_id,
          }}
          disclosure={disclosure}
          actions={
            failure && lifecycle ? (
              <Button variant="outline" onClick={lifecycle.retryStatus}>
                Retry setup status
              </Button>
            ) : undefined
          }
        />
      </section>
    );
  }
  if (checkingPreparation)
    return (
      <section ref={preparationRef} className="agent-surface agent-preparation">
        <AsyncStatus kind="loading" message="Checking setup access…" />
      </section>
    );
  if (!preparing || !detail) {
    const needsDraftBinding = intent && (pendingDraft.text || pendingDraft.error);
    const failedTurn = first?.turnSequence?.toString();
    const latestTurn = ready?.conversation.latestTurnId;
    const firstOutcome = failedTurn && ready?.conversation.turnOutcomes?.[failedTurn];
    const awaitingHistory = ready?.historyLoading || ready?.historyUnavailable;
    const showFirstTaskFailure =
      authorized &&
      firstTaskFailed &&
      !(Number(latestTurn) > (first?.turnSequence ?? 0)) &&
      firstOutcome === undefined &&
      (failedTurn === undefined || latestTurn === failedTurn || !awaitingHistory);
    const failedAttempt = JSON.stringify([first?.queuedAt, first?.failedAt, failedTurn]);
    return (
      <ActiveAgentSurface
        {...props}
        firstTaskUnconfirmed={firstTaskUnconfirmed}
        lifecycleFeedback={(dismissRef, restoreDismissFocus) => (
          <>
            {showFirstTaskFailure && (
              <FirstTaskFailureAlert
                key={JSON.stringify([viewerId, agentId, failedAttempt])}
                owner={viewerId}
                agentId={agentId}
                attempt={failedAttempt}
                hasTurn={failedTurn !== undefined}
                dismissRef={dismissRef}
                restoreDismissFocus={restoreDismissFocus}
              />
            )}
            {detail && authorized && !intent ? (
              <PreparationDraftRecovery
                client={client}
                viewerId={viewerId}
                detail={detail}
                draft={draft}
                authorized={
                  !controller.pendingMessage && !controller.pendingControl && !controller.pending
                }
                revision={pendingDraft.record?.revision}
                epoch={props.firstSendContext?.authEpoch}
              />
            ) : null}
            {needsDraftBinding ? (
              <PreparationDraft
                draft={pendingDraft}
                unavailableReason="Your original setup is still being checked. Keep or copy this follow-up while its saved binding is verified."
              />
            ) : null}
            {followup.feedback}
            {authorized && started && !needsDraftBinding ? null : followup.statusNotice}
            {!hasRequest ? followup.details : null}
          </>
        )}
      />
    );
  }
  const review = setupEnvironmentRoute(
    detail.status,
    detail.sandbox.id,
    viewerId,
    props.permissions?.deleteSandbox === true,
    controller.progressObservation,
  );
  const observation = controller.progressObservation;
  const confirmedSandbox =
    observation?.sandbox.id === detail.sandbox.id && !observation.stale
      ? observation.sandbox
      : undefined;
  const sandboxStatus = confirmedSandbox?.status ?? detail.sandbox.status;
  const setupFailure = detail.status === 'failed' || sandboxStatus === 'failed';
  const failureDetail = detail.failure ?? confirmedSandbox?.failure;
  const model = derivePreparationView({
    receipt: intent?.receipt,
    operation: recordedOperation,
    agentId,
    readError: failure,
    requestAccepted: first?.purpose === 'task',
    setupFailure: setupFailure
      ? [
          failureDetail?.detail ?? 'The Agent could not finish setup.',
          failureDetail?.remediation ?? 'Review its environment before trying again.',
        ].join(' ')
      : undefined,
    canonicalTitle: preparationTitle,
    initialTask: first?.purpose === 'task' && first.state === 'queued' ? 'not-started' : 'unknown',
    environmentReady: sandboxStatus === 'active' && detail.status !== 'starting',
  });
  return (
    <section ref={preparationRef} className={`agent-surface agent-preparation ${frame.host}`}>
      <PreparationView
        framed
        model={model}
        motion={{
          client,
          viewerId,
          ...props.firstSendContext,
          requestKey: intent?.key ?? detail.bootstrap?.operationId,
          agentId,
          incarnation: ready?.conversation.agentIncarnation,
        }}
        message={intent?.body.initial_message}
        disclosure={disclosure}
        recordedProgress={
          !recordedOperation ? (
            <ProvisioningProgress
              title="Recorded setup progress"
              steps={agentProgress(detail, ready?.sandboxEvents ?? [])}
              failure={setupFailure ? undefined : detail.failure}
            />
          ) : undefined
        }
        notices={
          <>
            {followup.feedback}
            {followup.statusNotice}
            <AgentCommandNotices
              controller={controller}
              unavailable={!authorized}
              starting={detail.status === 'starting'}
            />
            {ready?.historyUnavailable ? (
              <>
                <p role="alert">
                  Conversation updates interrupted. Earlier activity is not confirmed.
                </p>
                <Button variant="outline" onClick={controller.reload} disabled={historyCoolingDown}>
                  Try again
                </Button>
              </>
            ) : null}
            {controller.actionError ? <p role="alert">{controller.actionError}</p> : null}
            {controller.progressObservation?.stale ? (
              <AsyncStatus as="p" live="polite">
                Environment updates interrupted. Showing the last confirmed observation.
              </AsyncStatus>
            ) : null}
          </>
        }
        details={
          review ? (
            <Button variant="ghost" onClick={() => props.onNavigate(review)}>
              View cancellation options
            </Button>
          ) : undefined
        }
        draft={
          intent
            ? pendingDraft
            : draft
              ? {
                  text: draft.content,
                  change: draft.setContent,
                  error: draft.error,
                  retryStorage: draft.retryStorage,
                }
              : undefined
        }
      />
    </section>
  );
}
