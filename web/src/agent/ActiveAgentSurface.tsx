import { ComputerContext } from './environment/context';
import { SuggestedReplies } from './SuggestedReplies';
import { useAgentSuggestions } from './useAgentSuggestions';
import { useCallback, useMemo, useRef, useState, type ReactNode, type RefCallback } from 'react';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { recoverFocus } from '../ui/plate';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import { useConnectionGate } from '../connections/useConnectionGate';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { SandboxFundingNotice } from '../usage/SandboxFundingNotice';
import { useSandboxFunding } from '../data/sandboxStanding';
import { Composer } from './Composer';
import { SessionSettings, useSettingsBeforeSend } from './SessionSettings';
import { composerUsage } from './usage';
import { modelCatalogReady } from './modelReadiness';
import { AgentAccessRequests } from './AgentAccessRequests';
import { OwnerMessageStream } from './OwnerMessageStream';
import timeline from './TurnLayout.module.css';
import './Agent.css';
import { OwnerAgentHeader } from './OwnerAgentHeader';
import { agentHeaderActionHandler, agentHeaderStatus } from './headerActions';
import { ownerAgentEnvironment } from './ownerAgentEnvironment';
import { accessApprovalEnvironment } from './accessApprovalEnvironment';
import { AgentStatusPanel, agentPreparation } from './AgentStatusPanel';
import { ownerTurnAvailability, turnShowsStop, turnStatus } from './turnPresentation';
import type { SteeringMode } from './SteeringMode';
import {
  AgentOpening,
  AgentUnavailable,
  AgentCommandNotices,
  AgentHistoryFeedback,
  AgentSurfaceIssue,
  AgentConnectionSetup,
} from './AgentSurfaceStates';
import { AgentSandboxStatus } from './AgentSandboxStatus';
import { agentOriginEntries } from './source';
import { agentConnectionMenu } from './connectionReadiness';
import { useOwnerAgentAccess } from './useOwnerAgentAccess';
import { AgentInputQueue } from './AgentInputQueue';
import { visibleDraftJournal } from './visibleDraftJournal';
import { agentAttachmentUploader } from './attachmentUpload';
import { conversationMedia } from './mediaSources';
import { useOptimisticMessages } from './optimisticMessages';
import { queuePresentation } from './queuePresentation';
import { agentDisplayTitle } from './presentation';
import { usePreparedConfiguration } from './preparedConfiguration';
import { messageSubmission } from './messageSubmission';
import { useFirstTextSend } from './useFirstTextSend';
import { turnRetryAvailable } from './turnRetryAvailability';
import { ownerAgentIssue } from './controllerError';
import { openSandboxTab, sandboxTabPath } from '../sandbox/sandboxTabRoute';
import { useComposerViewport } from './useComposerViewport';
import styles from './AgentSurfaceStates.module.css';
import { useForegroundPresentation } from './foregroundPresentation';

const feedbackActions = ['dismiss'] as const;
const historyActions = ['retry'] as const;

export function ActiveAgentSurface(
  props: AgentSurfaceProps & {
    readonly firstTaskUnconfirmed?: boolean;
    readonly lifecycleFeedback?: (
      dismissRef: RefCallback<HTMLButtonElement>,
      restoreDismissFocus: () => void,
    ) => ReactNode;
  },
) {
  const {
    lifecycleFeedback,
    firstTaskUnconfirmed,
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
  const configureViewport = useComposerViewport();
  const surfaceRef = useRef<HTMLElement>(null);
  const attachSurface = useCallback(
    (surface: HTMLElement | null) => {
      surfaceRef.current = surface;
      const disconnect = configureViewport(surface);
      return () => {
        surfaceRef.current = null;
        disconnect?.();
      };
    },
    [configureViewport],
  );
  const headingFallback = useMemo(
    () => ({
      get current() {
        return surfaceRef.current?.querySelector<HTMLElement>('h1[tabindex]') ?? null;
      },
    }),
    [],
  );
  const composerFallback = useMemo(
    () => ({
      get current() {
        return (
          surfaceRef.current?.querySelector<HTMLElement>(
            '.agent-composer textarea:not(:disabled)',
          ) ?? headingFallback.current
        );
      },
    }),
    [headingFallback],
  );
  const { itemRef: feedbackActionRef } = useFocusRecovery({
    rootRef: surfaceRef,
    keys: feedbackActions,
    fallbackRef: headingFallback,
  });
  const dismissRef = useMemo(() => feedbackActionRef('dismiss'), [feedbackActionRef]);
  const manualHistoryRetry = useRef(false);
  const historyFallback = useMemo(
    () => ({
      get current() {
        return manualHistoryRetry.current ? composerFallback.current : headingFallback.current;
      },
    }),
    [composerFallback, headingFallback],
  );
  const { itemRef: historyActionRef } = useFocusRecovery({
    rootRef: surfaceRef,
    keys: historyActions,
    fallbackRef: historyFallback,
  });
  const retryRef = useMemo(() => {
    const track = historyActionRef('retry');
    return (button: HTMLButtonElement | null) => {
      if (button) manualHistoryRetry.current = false;
      track(button);
    };
  }, [historyActionRef]);
  const ownerAccess = useOwnerAgentAccess(props);
  const { state, source, provenance, originLabel, owner, readOnly, connection, feedback } =
    ownerAccess;
  const historyCoolingDown = useRetryCooldown(
    state.status === 'ready' ? state.historyRetryAt : undefined,
  );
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
    enabled: canUseConnection && !firstTaskUnconfirmed,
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
      !firstTaskUnconfirmed &&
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
  const foreground = useForegroundPresentation(
    props,
    readOnly,
    verified !== undefined,
    canUseConnection ? editing.inputAvailability : undefined,
  );
  const { controlReady } = foreground;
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
  const showHistory = currentHistory || foreground.checking;
  const suggestions = canUseConnection && !historyIncomplete ? editing.source : undefined;

  const submitMessage = messageSubmission({
    controller,
    beforeSend,
    optimistic,
    connection,
    connections,
    agentId,
    viewerId,
    readOnly: readOnly || firstTaskUnconfirmed === true,
    steeringMode,
    v2: state.v2,
  });
  const approvalBusy =
    controller.pending === 'approval' ||
    !controlReady ||
    !controller.inputAvailability.allowed ||
    controller.controlsUnavailable === true;
  const { issue, recoveryNotice, historyIssue } = ownerAgentIssue(
    state,
    controller,
    historyIncomplete,
    connectionError,
    connections.error,
  );
  const observed = foreground.observed;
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
    recoveryNotice || (accessUncertain && !foreground.checking) || currentSandbox === undefined,
  );
  const stopRetry = readOnly ? undefined : controller.stopRetry;
  const stopDisplay = readOnly ? undefined : (stopRetry ?? controller.stopPresentation);
  const conversationTurn = turnStatus(conversation, turnAvailability, stopping || !!stopDisplay);
  const connectionMenu = agentConnectionMenu(
    readOnly ? undefined : verified,
    connections,
    agentId,
    controller,
  );
  const canReadFiles = accessAuthorized && !readOnly;
  const sandboxId = detail.sandbox.id;
  const openEnvironment = () => onNavigate({ kind: 'sandbox', sandboxId });
  const showTerminal =
    (canReadFiles || foreground.checking) &&
    !historyIncomplete &&
    conversation.toolCalls.some((tool) => tool.kind === 'execute' && tool.output?.text);
  const uploadAttachment = agentAttachmentUploader(
    agentId,
    canUseConnection || foreground.checking ? lifecycleClient : undefined,
  );
  const commandPending = actionsBusy || controller.pending !== undefined;
  const inputPending =
    controller.pendingMessage !== undefined || controller.pendingControl === true;
  const canOpenScreen =
    detail.id === agentId && detail.desktop === true && (!accessUncertain || foreground.checking);
  const canReviewRetry = turnRetryAvailable(
    controller,
    canUseConnection && !foreground.checking,
    draft,
    actionsBusy,
  );
  const headerStopping = (!readOnly || foreground.checking) && running && stopping;
  const surface = (
    <ComputerContext value={computerObservation}>
      <section
        className={`agent-surface ${timeline.conversation}`}
        data-active-conversation=""
        ref={attachSurface}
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
          rechecking={foreground.checking}
          actionsBusy={commandPending || !controlReady}
          requestPending={commandPending}
          historyIncomplete={state.historyLoading === true || !controlReady}
          filesOpen={filesOpen}
          onFilesOpenChange={canOpenScreen ? onFilesOpenChange : undefined}
          onOpenFiles={canReadFiles || foreground.checking ? onOpenFiles : undefined}
          onOpenTerminal={showTerminal ? computerObservation?.openOperations : undefined}
          title={agentDisplayTitle(detail)}
          status={agentHeaderStatus(status, headerStopping)}
          activityStatus={state.activityStatus}
          announcesHistoryStatus={historyIssue !== undefined}
          activeRunStartedAt={showHistory && running ? activeRunStartedAt : undefined}
          turnId={showHistory && !running ? latestTurnId : undefined}
          taskAcceptance={
            accessUncertain && !foreground.checking ? undefined : detail.taskAcceptance
          }
          viewerId={viewerId}
          accessUncertain={accessUncertain}
          menu={[...agentOriginEntries(source, provenance, originLabel), ...connectionMenu.entries]}
          onMenuSelect={connectionMenu.select}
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
            issue={issue === historyIssue ? undefined : issue}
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
          {lifecycleFeedback?.(dismissRef, () =>
            recoverFocus(composerFallback.current, { preventScroll: true }),
          )}
        </div>
        <AgentHistoryFeedback
          message={historyIssue}
          loading={state.historyLoading === true}
          empty={conversation.messages.length === 0 && messageQueue.messages.length === 0}
          onRetry={
            state.historyUnavailable && !readOnly
              ? () => {
                  if (controller.reload()) manualHistoryRetry.current = true;
                }
              : undefined
          }
          retryRef={retryRef}
          retryCoolingDown={historyCoolingDown}
        />
        <div
          className={`${timeline.viewport} ${styles.conversationViewport}`}
          data-response-bound={conversation.responseBinding ? '' : undefined}
        >
          <OwnerMessageStream
            taskAcceptance={accessUncertain ? undefined : detail.taskAcceptance}
            onTaskDeliveryConfirmed={controller.refreshDetail}
            {...ownerAccess.streamAccess}
            feedback={feedback}
            user={user}
            viewPosition={viewPosition}
            historyLoading={historyIncomplete}
            showLiveCommands={currentHistory}
            conversation={conversation}
            stopping={!readOnly && stopping}
            stopPresentation={stopDisplay}
            turnAvailability={turnAvailability}
            agentStatus={status}
            optimisticMessages={messageQueue.messages}
            pendingInput={controller.pending === 'send' || messageQueue.items.length > 0}
            arrivalsEnabled={!accessUncertain}
            approvalBusy={approvalBusy}
            approvalReadOnly={readOnly || foreground.checking}
            onApproval={(id, decision) => void controller.approve(id, decision)}
            onReviewRetry={canReviewRetry ? editing.restore : undefined}
          >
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
                  ownerFunding?.blocked ||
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
              observation={observed}
              actionsDisabled={foreground.checking}
              onNavigate={onNavigate}
              onReviewEnvironment={reviewEnvironment}
            />
          </OwnerMessageStream>
        </div>
        <div className={`agent-surface__input ${timeline.inputStack}`}>
          <SandboxFundingNotice
            funding={ownerFunding}
            paused={currentSandbox?.status === 'paused'}
          />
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
            rechecking={foreground.checking}
            fundingBlocked={ownerFunding?.blocked}
            onRestart={
              (readOnly && !foreground.checking) ||
              ownerFunding?.blocked ||
              !detail.restartAvailable
                ? undefined
                : controller.restart
            }
            editorRef={editing.editorRef}
            suggestionScope={suggestions?.id}
            settings={
              ownerAccess.ownerMismatch ||
              connection.ownerMismatch ||
              (readOnly && !keepSettings && !foreground.checking)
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
                      rechecking={foreground.checking}
                      applyBlockedBy={foreground.settingsBlock}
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
            pausedNotice={foreground.pausedNotice}
            running={running}
            queueWhileRunning={state.v2 !== undefined && !firstTaskUnconfirmed}
            queueWhileStarting={state.v2 !== undefined}
            starting={starting}
            controlsUnavailable={controller.controlsUnavailable || !controlReady}
            responseControls={foreground.responseControls}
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
              firstTaskUnconfirmed
                ? { allowed: false, notice: foreground.inputAvailability.notice }
                : foreground.inputAvailability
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
  return (
    <AgentAccessRequests
      key={agentId}
      agentId={agentId}
      owner={viewerId}
      granted={detail.reach}
      sandboxId={sandboxId}
      {...accessApprovalEnvironment(currentSandbox, props, ownerFunding?.blocked)}
      running={running}
      eventRevision={conversation.agentCursor ?? conversation.cursor}
      enabled={!readOnly && viewerId !== undefined}
    >
      {surface}
    </AgentAccessRequests>
  );
}
