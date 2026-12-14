import { ComputerContext } from './environment/context';
import { SuggestedReplies } from './SuggestedReplies';
import { useAgentSuggestions } from './useAgentSuggestions';
import { useState, type ReactNode } from 'react';
import { useConnectionGate } from '../connections/useConnectionGate';
import { subscriptionService } from '../connections/client';
import type { AgentResourceState } from './controller';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { Composer } from './Composer';
import { SessionSettings, useSettingsBeforeSend } from './SessionSettings';
import { composerUsage } from './usage';
import { settingsApplyBlock } from './settingsApplyBlock';
import { modelCatalogReady } from './modelReadiness';
import { latestFeedbackAnswer, useMessageFeedback } from './useMessageFeedback';
import { OwnerMessageStream } from './OwnerMessageStream';
import timeline from './TurnLayout.module.css';
import { ToolCallLine } from './ToolCallRows';
import { toolOutcome } from './toolStatus';
import './Agent.css';
import { OwnerAgentHeader } from './OwnerAgentHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { agentHeaderMenu, agentHeaderActionHandler } from './headerActions';
import { AgentStatusPanel, agentPreparation } from './AgentStatusPanel';
import { ownerTurnAvailability, turnShowsStop, turnStatus } from './turnPresentation';
import type { SteeringMode } from './SteeringMode';
import {
  AgentOpening,
  AgentUnavailable,
  AgentCommandNotices,
  AgentSurfaceIssue,
  AgentConnectionSetup,
} from './AgentSurfaceStates';
import { AgentSandboxStatus } from './AgentSandboxStatus';
import { setupEnvironmentRoute } from './setupEnvironment';
import { agentOriginEntries, useAgentSource } from './source';
import { useAgentProvenance, useOwnerCreationLabel } from './provenance';
import { AgentInputQueue } from './AgentInputQueue';
import { visibleDraftJournal } from './visibleDraftJournal';
import { agentAttachmentUploader } from './attachmentUpload';
import { conversationMedia } from './mediaSources';
import { AgentAccessRequests } from './AccessRequestDialog';
import { reconnectAgentSubscription, useAgentConnectionReadiness } from './connectionReadiness';
import { useOptimisticMessages } from './optimisticMessages';
import { queuePresentation } from './queuePresentation';
import { agentDisplayTitle } from './presentation';
import { usePreparedConfiguration } from './preparedConfiguration';
import { messageSubmission } from './messageSubmission';
import { useFirstTextSend } from './useFirstTextSend';
import { composerInputAvailability } from './composerPresentation';
import { turnRetryAvailable } from './turnRetryAvailability';
import {
  agentHistoryIssue,
  isAgentAccessIssue,
  WORKSPACE_READ_RECONNECTING,
} from './controllerError';
import { openSandboxTab, sandboxTabPath } from '../sandbox/sandboxTabRoute';
import { useComposerViewport } from './useComposerViewport';
const SIGN_IN_AGAIN = 'subscription-sign-in';
const SIGN_IN_AGAIN_LABEL = 'Sign in to your ChatGPT subscription again';
export function ActiveAgentSurface({
  lifecycleFeedback,
  computerObservation,
  onViewDeletionStatus,
  suggestedReplies,
  lifecycleClient,
  draft,
  agentId,
  controller,
  viewPosition,
  filesOpen,
  onFilesOpenChange,
  onOpenFiles,
  onNavigate,
  viewerId,
  user,
  accessUncertain = false,
  accessAuthorized = false,
  firstSendContext,
  permissions,
  actionsBusy = false,
  onAgentAction,
}: AgentSurfaceProps & { readonly lifecycleFeedback?: ReactNode }) {
  const [selectedMode, setSteeringMode] = useState<SteeringMode>('queue');
  const { beforeSend, registerBeforeSend } = useSettingsBeforeSend();
  const surfaceRef = useComposerViewport();
  const state: AgentResourceState =
    controller.state.status === 'ready' && controller.state.detail.id !== agentId
      ? { status: 'loading' }
      : controller.state;
  useDocumentTitle(state.status === 'ready' ? agentDisplayTitle(state.detail) : undefined, 'task');
  const source = useAgentSource(agentId, state.status === 'ready' && !accessUncertain);
  const provenance = useAgentProvenance(agentId, state.status === 'ready' && !accessUncertain);
  const owner = controller.progressObservation?.sandbox.owner;
  const originLabel = useOwnerCreationLabel(provenance, owner, state.status === 'ready');
  const ownerMismatch = viewerId !== undefined && owner !== undefined && viewerId !== owner;
  const readOnly = accessUncertain || ownerMismatch;
  const cursor =
    state.status === 'ready' ? latestFeedbackAnswer(state.conversation.messages) : undefined;
  const feedbackReady = !readOnly && cursor !== undefined;
  const feedback = useMessageFeedback(agentId, viewerId, !ownerMismatch, cursor, feedbackReady);
  const connection = useAgentConnectionReadiness(
    agentId,
    viewerId,
    lifecycleClient,
    !readOnly && (state.status === 'ready' || (accessAuthorized && state.status !== 'error')),
  );
  const { verified, error: connectionError, discardPrepared } = connection;
  const canUseConnection = !readOnly && verified !== undefined;
  const draftJournal = visibleDraftJournal({
    accessAuthorized,
    ownerMismatch: connection.ownerMismatch,
    readOnly,
    viewerId,
    state,
    agentId,
  });
  const connections = useConnectionGate(!readOnly, connection.scope);
  const optimistic = useOptimisticMessages(
    connection.scope,
    !readOnly && state.status === 'ready',
    state.status === 'ready' ? state.conversation : undefined,
    state.status === 'ready' && state.v2?.owner === (viewerId ?? verified?.owner)
      ? state.v2
      : undefined,
    controller.readSuggestionRequest,
  );
  const editing = useAgentSuggestions({
    conversation: state.status === 'ready' ? state.conversation : undefined,
    viewerId: viewerId ?? verified?.owner ?? '',
    agentId,
    enabled: canUseConnection,
    acceptedInput: optimistic.messages.some((message) => message.state === 'accepted'),
    provided: suggestedReplies,
    controller,
  });
  const firstTextSend = useFirstTextSend({
    state,
    controller,
    client: lifecycleClient,
    agentId,
    owner: viewerId,
    authEpoch: firstSendContext?.authEpoch ?? 0,
    eligibleView:
      firstSendContext?.visible === true &&
      accessAuthorized &&
      !readOnly &&
      !editing.contextualInput &&
      !actionsBusy &&
      (draft === undefined || (!draft.recoveryBlocked && draft.attachments.length === 0)),
    connection,
    connections,
  });
  usePreparedConfiguration(state, connection.scope, discardPrepared);
  if (state.status === 'idle' || state.status === 'loading') return <AgentOpening />;
  if (state.status === 'error')
    return (
      <AgentUnavailable
        state={state}
        onRetry={controller.reload}
        onBack={() => onNavigate({ kind: 'inventory' })}
      />
    );
  const { detail, conversation } = state;
  const inputAvailability = composerInputAvailability(
    controller.inputAvailability,
    readOnly,
    accessUncertain,
    verified !== undefined,
  );
  const messageQueue = queuePresentation(
    conversation,
    optimistic.messages,
    controller.queuedInputs,
  );
  const status = detail.status;
  const title = agentDisplayTitle(detail);
  const { activeRunId, activeRunStartedAt, latestTurnId } = conversation;
  const running = activeRunId !== undefined;
  // A plain Stop receipt already owns cancellation for this turn. Its terminal
  // event may arrive later, but a follow-up needs only the ordinary input POST.
  const stopAccepted = controller.stopRequest === 'stopping' && !!controller.stopPresentation;
  const steeringMode = running && !stopAccepted ? selectedMode : 'send';
  const stopping =
    (state.v2 === undefined && controller.pending === 'interrupt') ||
    controller.stopRequest === 'stopping';
  const starting = controller.pending === 'send' && !running;
  const historyIncomplete = state.historyLoading === true || state.historyUnavailable === true;
  const currentHistory = !accessUncertain && !historyIncomplete;
  const suggestions = canUseConnection && !historyIncomplete ? editing.source : undefined;
  const controlReady = controller.controlBaselineReady ?? !historyIncomplete;
  const settingsPending = controller.pending !== undefined || !controlReady;
  const submitMessage = messageSubmission({
    controller,
    beforeSend,
    optimistic,
    connection,
    connections,
    agentId,
    viewerId,
    readOnly,
    steeringMode,
    v2: state.v2,
  });
  const approvalBusy =
    controller.pending === 'approval' ||
    !controlReady ||
    !controller.inputAvailability.allowed ||
    controller.controlsUnavailable === true;
  const historyIssue = agentHistoryIssue(state);
  const streamIssue = status === 'failed' ? undefined : controller.streamError;
  const recoveryNotice =
    historyIncomplete || state.workspaceUnavailable || streamIssue !== undefined;
  const issue = state.workspaceUnavailable
    ? WORKSPACE_READ_RECONNECTING
    : (streamIssue ??
      historyIssue ??
      connectionError ??
      connections.error ??
      (controller.pendingInterruption ||
      (controller.stopRetry && !isAgentAccessIssue(controller.actionError))
        ? undefined
        : controller.actionError));
  const observed = controller.progressObservation;
  const setupRoute = setupEnvironmentRoute(
    status,
    detail.sandbox.id,
    viewerId,
    !readOnly && permissions?.deleteSandbox === true,
    observed,
  );
  const reviewEnvironment = setupRoute ? () => onNavigate(setupRoute) : undefined;
  const currentSandbox = observed?.sandbox.id === detail.sandbox.id ? observed.sandbox : undefined;
  const parentSandbox = (observed?.stale === false ? currentSandbox : undefined) ?? detail.sandbox;
  const preparation = agentPreparation(detail, state.sandboxEvents);
  const turnAvailability = ownerTurnAvailability(
    parentSandbox,
    status,
    preparation !== undefined || (recoveryNotice && issue !== undefined && !controller.stopRetry),
    recoveryNotice || accessUncertain || observed?.stale === true,
  );
  const stopRetry = readOnly ? undefined : controller.stopRetry;
  const stopDisplay = readOnly ? undefined : (stopRetry ?? controller.stopPresentation);
  const conversationTurn = turnStatus(conversation, turnAvailability, stopping || !!stopDisplay);
  const headerMenu = agentHeaderMenu(status, readOnly ? undefined : permissions, {
    sandbox: currentSandbox,
    viewerId,
    stale: observed?.stale,
    busy: actionsBusy,
  });
  const signInAgain =
    !readOnly && verified?.services.some((service) => service.service === subscriptionService);
  const canReadFiles = accessAuthorized && !readOnly;
  const sandboxId = detail.sandbox.id;
  const openEnvironment = () => onNavigate({ kind: 'sandbox', sandboxId });
  const showTerminal =
    canReadFiles &&
    currentHistory &&
    conversation.toolCalls.some((tool) => tool.kind === 'execute' && tool.output?.text);
  const uploadAttachment = agentAttachmentUploader(
    agentId,
    canUseConnection ? lifecycleClient : undefined,
  );
  const commandPending = actionsBusy || controller.pending !== undefined;
  const inputPending =
    controller.pendingMessage !== undefined || controller.pendingControl === true;
  const canReviewRetry = turnRetryAvailable(controller, canUseConnection, draft, actionsBusy);
  return (
    <ComputerContext value={computerObservation}>
      <section className="agent-surface" data-active-conversation="" ref={surfaceRef}>
        {connections.dialog}
        <OwnerAgentHeader
          onViewDeletionStatus={onViewDeletionStatus}
          onTitleUpdated={controller.applyAgentTitle}
          detail={detail}
          parentSandbox={parentSandbox}
          environmentHref={readOnly ? undefined : sandboxTabPath(sandboxId, 'overview')}
          onOpenEnvironment={readOnly ? undefined : openEnvironment}
          onOpenProgress={
            readOnly ? undefined : () => openSandboxTab(openEnvironment, sandboxId, 'activity')
          }
          readOnly={readOnly}
          actionsBusy={commandPending || !controlReady}
          requestPending={commandPending}
          historyIncomplete={state.historyLoading === true || !controlReady}
          filesOpen={filesOpen}
          onFilesOpenChange={accessUncertain ? undefined : onFilesOpenChange}
          onOpenFiles={canReadFiles ? onOpenFiles : undefined}
          onOpenTerminal={showTerminal ? computerObservation?.openOperations : undefined}
          title={title}
          status={
            !readOnly &&
            running &&
            stopping &&
            (status === 'ready' || status === 'working' || status === 'waiting_approval')
              ? 'stopping'
              : status
          }
          activityStatus={state.activityStatus}
          activeRunStartedAt={currentHistory && running ? activeRunStartedAt : undefined}
          turnId={currentHistory && !running ? latestTurnId : undefined}
          taskAcceptance={accessUncertain ? undefined : detail.taskAcceptance}
          viewerId={viewerId}
          accessUncertain={accessUncertain}
          menu={[
            ...agentOriginEntries(source, provenance, originLabel),
            ...(signInAgain ? [{ id: SIGN_IN_AGAIN, label: SIGN_IN_AGAIN_LABEL }] : []),
          ]}
          onMenuSelect={(id) => {
            if (id === SIGN_IN_AGAIN) reconnectAgentSubscription(connections, agentId, controller);
          }}
          moreActions={headerMenu}
          onReviewEnvironment={reviewEnvironment}
          onMoreAction={agentHeaderActionHandler(
            agentId,
            readOnly,
            onAgentAction,
            openEnvironment,
            currentSandbox?.id,
          )}
        />
        <div className="agent-surface__alerts">
          <AgentAccessRequests
            key={`access:${agentId}`}
            agentId={agentId}
            owner={viewerId}
            granted={detail.reach}
            sandboxStatus={detail.sandbox.status}
            running={running}
            eventRevision={conversation.agentCursor ?? conversation.cursor}
            enabled={!readOnly && viewerId !== undefined}
          />
          <AgentSurfaceIssue
            issue={issue}
            restoreFocus={issue !== undefined && issue === controller.actionError}
            unconfirmed={inputPending}
            historyIncomplete={recoveryNotice}
            onRetry={connectionError && !readOnly ? connection.retry : undefined}
            retryScheduled={connection.retryScheduled}
            onDismiss={() => {
              connection.clearError();
              connections.clearError();
              controller.clearActionError();
            }}
          />
          {lifecycleFeedback}
        </div>
        <div className={timeline.viewport}>
          <OwnerMessageStream
            taskAcceptance={accessUncertain ? undefined : detail.taskAcceptance}
            onTaskDeliveryConfirmed={controller.refreshDetail}
            client={lifecycleClient}
            agentId={agentId}
            viewerId={viewerId}
            authorized={!accessUncertain && accessAuthorized}
            feedback={feedback}
            user={user}
            viewPosition={viewPosition}
            historyLoading={historyIncomplete}
            conversation={conversation}
            stopping={!readOnly && stopping}
            stopPresentation={stopDisplay}
            turnAvailability={turnAvailability}
            agentStatus={status}
            optimisticMessages={messageQueue.messages}
            pendingInput={controller.pending === 'send' || messageQueue.items.length > 0}
            arrivalsEnabled={!accessUncertain}
            approvalBusy={approvalBusy}
            approvalReadOnly={readOnly}
            onApproval={(id, decision) => void controller.approve(id, decision)}
            onReviewRetry={canReviewRetry ? editing.restore : undefined}
          >
            {currentHistory &&
              conversation.toolCalls.map(
                (tool) =>
                  tool.kind === 'execute' &&
                  toolOutcome(tool, activeRunId) === 'running' && (
                    <ToolCallLine key={tool.id} tool={tool} activeRunId={activeRunId} />
                  ),
              )}
            <AgentCommandNotices
              key={JSON.stringify([agentId, viewerId])}
              controller={controller}
              unavailable={readOnly || !controlReady}
              starting={status === 'starting'}
              stopRetry={stopRetry}
            />
            {preparation && (
              <AgentStatusPanel detail={detail} preparation={preparation} observation={observed} />
            )}
            {suggestions && (
              <SuggestedReplies
                onEdit={editing.admissionAllowed ? editing.edit : undefined}
                key={suggestions.id}
                suggestions={suggestions}
                controller={controller}
                disabled={
                  !editing.admissionAllowed ||
                  connections.pending ||
                  !controller.inputAvailability.allowed ||
                  controller.pending !== undefined ||
                  inputPending
                }
                onSend={(text, accepted, refused) =>
                  submitMessage(text, accepted, suggestions.scope, refused)
                }
              />
            )}
            <AgentSandboxStatus
              observation={controller.progressObservation}
              onNavigate={onNavigate}
              onReviewEnvironment={reviewEnvironment}
            />
          </OwnerMessageStream>
        </div>
        <div className="agent-surface__input">
          <AgentInputQueue
            controller={controller}
            queue={messageQueue}
            readOnly={readOnly}
            controlReady={controlReady}
            verified={verified !== undefined}
            draftJournal={draftJournal}
            draftIdentityCurrent={connection.ownerIdentityCurrent}
            draftBlocked={draft?.recoveryBlocked}
            onRestore={editing.restore}
            uploadAttachment={uploadAttachment}
            user={user}
          />
          <Composer
            onRestart={readOnly || !detail.restartAvailable ? undefined : controller.restart}
            editorRef={editing.editorRef}
            suggestionScope={suggestions?.id}
            settings={
              readOnly
                ? undefined
                : (statusSlot) => (
                    <SessionSettings
                      beforeSend={registerBeforeSend}
                      statusSlot={statusSlot}
                      usage={composerUsage(conversation)}
                      key={`settings:${viewerId}:${agentId}`}
                      agentId={agentId}
                      viewerId={viewerId}
                      active={!accessUncertain}
                      runtimeReady={modelCatalogReady(detail, observed, state.sandboxEvents)}
                      applyBlockedBy={settingsApplyBlock(status, running, settingsPending)}
                    />
                  )
            }
            steeringMode={steeringMode}
            onSteeringModeChange={state.v2 === undefined ? undefined : setSteeringMode}
            draft={draft}
            availableCommands={readOnly ? undefined : conversation.availableCommands}
            key={`composer:${viewerId}:${agentId}`}
            quickMessages={
              source.status === 'ready' && source.value.access !== 'shared'
                ? source.value.trigger?.quick_messages
                : undefined
            }
            status={status}
            pausedNotice={
              conversation.livePausedNotice === undefined
                ? detail.pausedNotice
                : (conversation.livePausedNotice ?? undefined)
            }
            running={running}
            queueWhileRunning={state.v2 !== undefined}
            queueWhileStarting={state.v2 !== undefined}
            starting={starting}
            controlsUnavailable={controller.controlsUnavailable || !controlReady}
            responseControls={
              accessUncertain
                ? 'checking-access'
                : readOnly
                  ? 'denied'
                  : !controlReady
                    ? 'checking'
                    : controller.responseControls
            }
            responseStopState={{
              turn: activeRunId,
              request: controller.stopRequest,
              statusInConversation: turnShowsStop(conversationTurn, stopDisplay),
              presentation: stopDisplay,
            }}
            inputCoolingDown={controller.inputCoolingDown}
            requestPending={inputPending}
            acceptedMessage={controller.acceptedMessage}
            acceptedSteeringMessage={controller.acceptedSteeringMessage}
            acceptedInterruptionMessage={controller.acceptedInterruptionMessage}
            uploadAttachment={uploadAttachment}
            attachmentMedia={conversationMedia(agentId, lifecycleClient?.files, canReadFiles)}
            firstTextSend={firstTextSend}
            inputAvailability={
              canUseConnection ? editing.inputAvailability(inputAvailability) : inputAvailability
            }
            busy={
              connections.pending ||
              (controller.pending !== undefined && controller.pending !== 'send')
            }
            stopping={state.v2 === undefined && stopping}
            onSend={(content, accepted, brokerReport) =>
              brokerReport
                ? submitMessage(content, accepted, undefined, undefined, brokerReport)
                : editing.send(submitMessage, content, accepted)
            }
            onStop={controller.interrupt}
          />
        </div>
        {verified === undefined && connection.needed && !readOnly && !firstTextSend.pending ? (
          <AgentConnectionSetup
            agentId={agentId}
            owner={viewerId}
            explicit={firstTextSend.available}
            gate={connections}
            onReady={connection.accept}
            onCancel={() => onNavigate({ kind: 'home' })}
          />
        ) : null}
      </section>
    </ComputerContext>
  );
}
