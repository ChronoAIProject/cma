import { ComputerContext } from './environment/context';
import { useAgentSuggestions } from './useAgentSuggestions';
import { useState, type ReactNode } from 'react';
import { useConnectionGate } from '../connections/useConnectionGate';
import { subscriptionService } from '../connections/client';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { useSandboxFunding } from '../data/sandboxStanding';
import { useSettingsBeforeSend } from './SessionSettings';
import './Agent.css';
import { OwnerAgentHeader } from './OwnerAgentHeader';
import { agentHeaderActionHandler } from './headerActions';
import { ownerAgentEnvironment } from './ownerAgentEnvironment';
import { agentPreparation } from './AgentStatusPanel';
import { ownerTurnAvailability, turnStatus } from './turnPresentation';
import type { SteeringMode } from './SteeringMode';
import {
  AgentOpening,
  AgentUnavailable,
  AgentHistoryRetry,
  AgentSurfaceIssue,
  AgentConnectionSetup,
} from './AgentSurfaceStates';
import { agentOriginEntries } from './source';
import { useOwnerAgentAccess } from './useOwnerAgentAccess';
import { visibleDraftJournal } from './visibleDraftJournal';
import { agentAttachmentUploader } from './attachmentUpload';
import { reconnectAgentSubscription } from './connectionReadiness';
import { useOptimisticMessages } from './optimisticMessages';
import { queuePresentation } from './queuePresentation';
import { agentDisplayTitle } from './presentation';
import { usePreparedConfiguration } from './preparedConfiguration';
import { messageSubmission } from './messageSubmission';
import { useFirstTextSend } from './useFirstTextSend';
import { composerInputAvailability } from './composerPresentation';
import { turnRetryAvailable } from './turnRetryAvailability';
import { ownerAgentIssue } from './controllerError';
import { openSandboxTab, sandboxTabPath } from '../sandbox/sandboxTabRoute';
import { useComposerViewport } from './useComposerViewport';
import { OwnerConversation } from './OwnerConversation';
import { OwnerInputStack } from './OwnerInputStack';
import styles from './AgentSurfaceStates.module.css';
import timeline from './TurnLayout.module.css';
const SIGN_IN_AGAIN = 'subscription-sign-in';
const SIGN_IN_AGAIN_LABEL = 'Sign in to your ChatGPT subscription again';
export function ActiveAgentSurface(
  props: AgentSurfaceProps & { readonly lifecycleFeedback?: ReactNode },
) {
  const {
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
    keepSettings = false,
    firstSendContext,
    permissions,
    actionsBusy = false,
    onAgentAction,
  } = props;
  const [selectedMode, setSteeringMode] = useState<SteeringMode>('queue');
  const { beforeSend, registerBeforeSend } = useSettingsBeforeSend();
  const surfaceRef = useComposerViewport();
  const ownerAccess = useOwnerAgentAccess(props);
  const { state, source, provenance, originLabel, owner, readOnly, connection, feedback } =
    ownerAccess;
  const funding = useSandboxFunding();
  const ownerFunding =
    viewerId !== undefined && viewerId === owner && !readOnly ? funding : undefined;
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
  let inputAvailability = composerInputAvailability(
    controller.inputAvailability,
    readOnly,
    accessUncertain,
    verified !== undefined,
  );
  if (canUseConnection) inputAvailability = editing.inputAvailability(inputAvailability);
  const pausedNotice =
    conversation.livePausedNotice === undefined
      ? detail.pausedNotice
      : (conversation.livePausedNotice ?? undefined);
  const messageQueue = queuePresentation(
    conversation,
    optimistic.messages,
    controller.queuedInputs,
  );
  const status = detail.status;
  const { activeRunId, activeRunStartedAt, latestTurnId } = conversation;
  const running = activeRunId !== undefined;
  // A Stop receipt admits ordinary follow-ups before the terminal event arrives.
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
  const { issue, recoveryNotice, historyRetry, historyIssue } = ownerAgentIssue(
    state,
    controller,
    historyIncomplete,
    connectionError,
    connections.error,
  );
  const observed = controller.progressObservation;
  const { reviewEnvironment, currentSandbox, headerMenu } = ownerAgentEnvironment(
    detail,
    viewerId,
    readOnly,
    observed,
    permissions,
    actionsBusy,
    onNavigate,
  );
  const preparation = agentPreparation(detail, state.sandboxEvents);
  const turnAvailability = ownerTurnAvailability(
    currentSandbox ?? detail.sandbox,
    status,
    preparation !== undefined || (recoveryNotice && issue !== undefined && !controller.stopRetry),
    recoveryNotice || accessUncertain || currentSandbox === undefined,
  );
  const stopRetry = readOnly ? undefined : controller.stopRetry;
  const stopDisplay = readOnly ? undefined : (stopRetry ?? controller.stopPresentation);
  const conversationTurn = turnStatus(conversation, turnAvailability, stopping || !!stopDisplay);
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
  const canOpenScreen = detail.id === agentId && detail.desktop === true && !accessUncertain;
  const canReviewRetry = turnRetryAvailable(controller, canUseConnection, draft, actionsBusy);
  return (
    <ComputerContext value={computerObservation}>
      <section
        className={`agent-surface ${timeline.conversation}`}
        data-active-conversation=""
        ref={surfaceRef}
      >
        {connections.dialog}
        <OwnerAgentHeader
          onViewDeletionStatus={onViewDeletionStatus}
          onTitleUpdated={controller.applyAgentTitle}
          detail={detail}
          parentSandbox={currentSandbox}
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
          onFilesOpenChange={canOpenScreen ? onFilesOpenChange : undefined}
          onOpenFiles={canReadFiles ? onOpenFiles : undefined}
          onOpenTerminal={showTerminal ? computerObservation?.openOperations : undefined}
          title={agentDisplayTitle(detail)}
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
        <div className={`agent-surface__alerts ${styles.alerts}`}>
          <AgentSurfaceIssue
            issue={historyRetry ? undefined : issue}
            restoreFocus={issue !== undefined && issue === controller.actionError}
            unconfirmed={inputPending}
            historyIncomplete={recoveryNotice}
            historyLoading={state.historyLoading && issue === historyIssue}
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
        <AgentHistoryRetry issue={historyRetry} />
        <OwnerConversation
          agentId={agentId}
          viewerId={viewerId}
          user={user}
          controller={controller}
          viewPosition={viewPosition}
          onNavigate={onNavigate}
          detail={detail}
          conversation={conversation}
          accessUncertain={accessUncertain}
          ownerAccess={ownerAccess}
          feedback={feedback}
          historyIncomplete={historyIncomplete}
          readOnly={readOnly}
          stopping={stopping}
          stopDisplay={stopDisplay}
          turnAvailability={turnAvailability}
          status={status}
          messageQueue={messageQueue}
          approvalBusy={approvalBusy}
          canReviewRetry={canReviewRetry}
          editing={editing}
          running={running}
          currentHistory={currentHistory}
          activeRunId={activeRunId}
          controlReady={controlReady}
          stopRetry={stopRetry}
          preparation={preparation}
          observed={observed}
          suggestions={suggestions}
          ownerFunding={ownerFunding}
          connections={connections}
          inputPending={inputPending}
          submitMessage={submitMessage}
          reviewEnvironment={reviewEnvironment}
        />
        <OwnerInputStack
          agentId={agentId}
          viewerId={viewerId}
          user={user}
          controller={controller}
          draft={draft}
          lifecycleClient={lifecycleClient}
          ownerFunding={ownerFunding}
          currentSandbox={currentSandbox}
          messageQueue={messageQueue}
          readOnly={readOnly}
          controlReady={controlReady}
          verified={verified}
          draftJournal={draftJournal}
          connection={connection}
          editing={editing}
          uploadAttachment={uploadAttachment}
          detail={detail}
          suggestions={suggestions}
          ownerAccess={ownerAccess}
          keepSettings={keepSettings}
          registerBeforeSend={registerBeforeSend}
          conversation={conversation}
          accessUncertain={accessUncertain}
          observed={observed}
          state={state}
          settingsPending={settingsPending}
          steeringMode={steeringMode}
          setSteeringMode={setSteeringMode}
          source={source}
          status={status}
          pausedNotice={pausedNotice}
          running={running}
          starting={starting}
          activeRunId={activeRunId}
          conversationTurn={conversationTurn}
          stopDisplay={stopDisplay}
          inputPending={inputPending}
          canReadFiles={canReadFiles}
          firstTextSend={firstTextSend}
          inputAvailability={inputAvailability}
          connections={connections}
          stopping={stopping}
          submitMessage={submitMessage}
        />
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
