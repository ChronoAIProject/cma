import { ComputerContext } from './environment/context';
import { SuggestedReplies } from './SuggestedReplies';
import { useAgentSuggestions } from './useAgentSuggestions';
import { useCallback, useRef, useState, type ReactNode } from 'react';
import { useConnectionGate } from '../connections/useConnectionGate';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { focusLostToDocument } from '../ui/focus';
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
import { composer, mayStart, stopTarget, stopView, useCurrentInput } from './live';
import type { SteeringMode } from './SteeringMode';
import {
  AgentOpening,
  AgentUnavailable,
  AgentCommandNotices,
  AgentHistoryRetry,
  AgentSurfaceIssue,
  AgentConnectionSetup,
} from './AgentSurfaceStates';
import { AgentSandboxStatus } from './AgentSandboxStatus';
import { agentOriginEntries } from './source';
import { agentConnectionMenu } from './connectionReadiness';
import { useOwnerAgentAccess } from './useOwnerAgentAccess';
import { AgentInputQueue } from './AgentInputQueue';
import { agentAttachmentUploader } from './attachmentUpload';
import { conversationMedia } from './mediaSources';
import { agentDisplayTitle } from './presentation';
import { usePreparedConfiguration } from './preparedConfiguration';
import { useMessageBox } from './useMessageBox';
import { useMessageSending } from './useMessageSending';
import { useShownMessages } from './useShownMessages';
import { useFirstTextSend } from './useFirstTextSend';
import { turnRetryAvailable } from './turnRetryAvailability';
import { ownerAgentIssue } from './controllerError';
import { openSandboxTab, sandboxTabPath } from '../sandbox/sandboxTabRoute';
import { useComposerViewport } from './useComposerViewport';
import styles from './AgentSurfaceStates.module.css';
import { useForegroundPresentation } from './foregroundPresentation';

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
  const viewportRef = useComposerViewport();
  const surfaceElement = useRef<HTMLElement>(null);
  /** The message box has the focus only because the button that was pressed could not keep it. */
  const focusHeld = useRef(false);
  const surfaceRef = useCallback(
    (element: HTMLElement | null) => {
      surfaceElement.current = element;
      return viewportRef(element);
    },
    [viewportRef],
  );
  const ownerAccess = useOwnerAgentAccess(props);
  const { state, source, provenance, originLabel, owner, readOnly, connection, feedback } =
    ownerAccess;
  const funding = useSandboxFunding();
  const ownerFunding =
    viewerId !== undefined && viewerId === owner && !readOnly ? funding : undefined;
  const { verified, error: connectionError, discardPrepared } = connection;
  const canUseConnection = !readOnly && verified !== undefined;
  const connections = useConnectionGate(!readOnly, connection.scope);
  const input = useCurrentInput(controller.input);
  const box = useMessageBox(controller.messages, readOnly ? undefined : draft, input.inBox);
  const sending = useMessageSending({
    controller,
    beforeSend,
    connection,
    connections,
    agentId,
    viewerId,
    readOnly,
  });
  const ready = state.status === 'ready' ? state : undefined;
  const editing = useAgentSuggestions({
    conversation: ready?.conversation,
    viewerId: viewerId ?? verified?.owner ?? '',
    agentId,
    enabled: canUseConnection,
    input,
    provided: suggestedReplies,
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
  const foreground = useForegroundPresentation(
    props,
    readOnly,
    verified !== undefined,
    canUseConnection ? editing.inputAvailability : undefined,
  );
  const { controlReady, stop } = foreground;
  const shown = useShownMessages({
    agentId,
    input,
    list: ready?.v2 !== undefined,
    sandbox: controller.progressObservation?.sandbox ?? ready?.detail.sandbox,
    reply:
      ready?.conversation.activeRunId === undefined
        ? 'none'
        : stop.phase === 'stopping'
          ? 'stopping'
          : 'running',
  });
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
  const status = detail.status;
  const { activeRunId, activeRunStartedAt, latestTurnId } = conversation;
  const running = activeRunId !== undefined;
  const stopShown = stopView(stop);
  // An accepted Stop admits ordinary follow-ups before the response has ended.
  const stopAccepted = state.v2 !== undefined && stop.phase === 'stopping' && !stop.withMessage;
  const steeringMode = running && !stopAccepted ? selectedMode : 'send';
  const historyIncomplete = state.historyLoading === true || state.historyUnavailable === true;
  const currentHistory = !accessUncertain && !historyIncomplete;
  const showHistory = currentHistory || foreground.checking;
  const suggestions = canUseConnection && !historyIncomplete ? editing.source : undefined;

  const { because, text: waitText } = composer(input);
  const underWay = sending.preparing || because === 'under-way';
  const held = input.blocked === 'loading' || because === 'wait';
  const interrupts = steeringMode === 'interrupt' ? stopTarget(conversation) : undefined;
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
    preparation !== undefined ||
      (recoveryNotice && issue !== undefined && stop.phase !== 'needs_recovery'),
    recoveryNotice || (accessUncertain && !foreground.checking) || currentSandbox === undefined,
  );
  const conversationTurn = turnStatus(conversation, turnAvailability, stopShown.atReply);
  const checkStatus = () => void controller.continueStop?.('reload');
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
  const canOpenScreen =
    detail.id === agentId && detail.desktop === true && (!accessUncertain || foreground.checking);
  const canReviewRetry = turnRetryAvailable(
    controller,
    canUseConnection && !foreground.checking,
    draft,
    actionsBusy,
  );
  const headerStopping = running && stopShown.inProgress;
  const surface = (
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
            issue={historyRetry ? undefined : issue}
            restoreFocus={issue !== undefined && issue === controller.actionError}
            unconfirmed={controller.pendingControl}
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
            stop={stop}
            onReload={foreground.checking ? undefined : checkStatus}
            turnAvailability={turnAvailability}
            agentStatus={status}
            sentMessages={shown.sent}
            pendingInput={sending.preparing || mayStart(input)}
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
              stop={stop}
            />
            {preparation && (
              <AgentStatusPanel detail={detail} preparation={preparation} observation={observed} />
            )}
            {suggestions && (
              <SuggestedReplies
                onEdit={editing.admissionAllowed ? editing.edit : undefined}
                key={suggestions.id}
                suggestions={suggestions}
                input={input}
                disabled={
                  ownerFunding?.blocked ||
                  !editing.admissionAllowed ||
                  connections.pending ||
                  !controller.inputAvailability.allowed ||
                  controller.pending !== undefined ||
                  sending.preparing ||
                  because !== undefined
                }
                onSend={(text, accepted) =>
                  sending.send({
                    text,
                    request: { kind: 'answer', answer: suggestions.scope },
                    accepted,
                    // It never was in the message box.
                    press: { current: () => true, saved: () => {} },
                  })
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
            input={readOnly && !input.blocked ? { ...input, blocked: 'read-only' } : input}
            waiting={shown.waiting}
            queue={shown.queue}
            sandbox={shown.sandbox}
            box={box}
            find={(place) =>
              surfaceElement.current?.querySelector<HTMLElement>(
                place === 'conversation' ? '[data-conversation]' : '.agent-composer textarea',
              )
            }
            mayTakeFocus={() => focusHeld.current || focusLostToDocument()}
            showEdits={accessAuthorized && !readOnly}
            disabled={readOnly || !controlReady || !controller.inputAvailability.allowed}
            uploadAttachment={uploadAttachment}
            onEditing={shown.onEditing}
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
              ownerAccess.ownerMismatch || (readOnly && !keepSettings && !foreground.checking)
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
            queueWhileRunning={state.v2 !== undefined}
            queueWhileStarting={state.v2 !== undefined}
            controlsUnavailable={controller.controlsUnavailable || !controlReady}
            stop={stop}
            stopShownAtReply={turnShowsStop(conversationTurn, stop)}
            uploadAttachment={uploadAttachment}
            attachmentMedia={conversationMedia(agentId, lifecycleClient?.files, canReadFiles)}
            firstTextSend={firstTextSend}
            inputAvailability={
              held
                ? { allowed: false, notice: waitText ?? foreground.inputAvailability.notice }
                : foreground.inputAvailability
            }
            busy={
              connections.pending ||
              controller.pending !== undefined ||
              input.blocked === 'stopping'
            }
            sending={underWay}
            onSend={(text, press) => {
              const answer = editing.asAnswer();
              const saved = () => {
                press.saved();
                answer?.saved();
              };
              return sending.send({ text, ...answer, interrupts, press: { ...press, saved } });
            }}
            onFocusHeld={(held) => {
              focusHeld.current = held;
            }}
            onStop={controller.interrupt}
            onReload={checkStatus}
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
