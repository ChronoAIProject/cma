import type { useConnectionGate } from '../connections/useConnectionGate';
import type { useSandboxFunding } from '../data/sandboxStanding';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { AgentCommandNotices } from './AgentSurfaceStates';
import { AgentSandboxStatus } from './AgentSandboxStatus';
import { AgentStatusPanel, type agentPreparation } from './AgentStatusPanel';
import type { AgentController, AgentResourceState } from './controllerTypes';
import type { messageSubmission } from './messageSubmission';
import { OwnerMessageStream } from './OwnerMessageStream';
import type { ownerAgentEnvironment } from './ownerAgentEnvironment';
import type { queuePresentation } from './queuePresentation';
import { SuggestedReplies } from './SuggestedReplies';
import { RunningCommandRows } from './ToolCallRows';
import type { TurnAvailability } from './turnPresentation';
import type { useAgentSuggestions } from './useAgentSuggestions';
import type { useOwnerAgentAccess } from './useOwnerAgentAccess';
import styles from './AgentSurfaceStates.module.css';
import timeline from './TurnLayout.module.css';

type ReadyState = Extract<AgentResourceState, { status: 'ready' }>;
type OwnerAccess = ReturnType<typeof useOwnerAgentAccess>;

interface OwnerConversationProps extends Pick<
  AgentSurfaceProps,
  'agentId' | 'viewerId' | 'user' | 'controller' | 'viewPosition' | 'onNavigate'
> {
  readonly detail: ReadyState['detail'];
  readonly conversation: ReadyState['conversation'];
  readonly accessUncertain: boolean;
  readonly ownerAccess: Pick<OwnerAccess, 'streamAccess'>;
  readonly feedback: OwnerAccess['feedback'];
  readonly historyIncomplete: boolean;
  readonly readOnly: boolean;
  readonly stopping: boolean;
  readonly stopDisplay: AgentController['stopRetry'] | AgentController['stopPresentation'];
  readonly turnAvailability: TurnAvailability;
  readonly status: ReadyState['detail']['status'];
  readonly messageQueue: ReturnType<typeof queuePresentation>;
  readonly approvalBusy: boolean;
  readonly canReviewRetry: boolean;
  readonly editing: ReturnType<typeof useAgentSuggestions>;
  readonly running: boolean;
  readonly currentHistory: boolean;
  readonly activeRunId: ReadyState['conversation']['activeRunId'];
  readonly controlReady: boolean;
  readonly stopRetry: AgentController['stopRetry'];
  readonly preparation: ReturnType<typeof agentPreparation>;
  readonly observed: AgentController['progressObservation'];
  readonly suggestions: ReturnType<typeof useAgentSuggestions>['source'];
  readonly ownerFunding: ReturnType<typeof useSandboxFunding>;
  readonly connections: Pick<ReturnType<typeof useConnectionGate>, 'pending'>;
  readonly inputPending: boolean;
  readonly submitMessage: ReturnType<typeof messageSubmission>;
  readonly reviewEnvironment: ReturnType<typeof ownerAgentEnvironment>['reviewEnvironment'];
}

export function OwnerConversation({
  agentId,
  viewerId,
  user,
  controller,
  viewPosition,
  onNavigate,
  detail,
  conversation,
  accessUncertain,
  ownerAccess,
  feedback,
  historyIncomplete,
  readOnly,
  stopping,
  stopDisplay,
  turnAvailability,
  status,
  messageQueue,
  approvalBusy,
  canReviewRetry,
  editing,
  running,
  currentHistory,
  activeRunId,
  controlReady,
  stopRetry,
  preparation,
  observed,
  suggestions,
  ownerFunding,
  connections,
  inputPending,
  submitMessage,
  reviewEnvironment,
}: OwnerConversationProps) {
  return (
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
        accessRequests={{
          granted: detail.reach,
          sandboxStatus: detail.sandbox.status,
          running,
          eventRevision: conversation.agentCursor ?? conversation.cursor,
          enabled: !readOnly && viewerId !== undefined,
        }}
      >
        {currentHistory && (
          <RunningCommandRows tools={conversation.toolCalls} activeRunId={activeRunId} />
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
          onNavigate={onNavigate}
          onReviewEnvironment={reviewEnvironment}
        />
      </OwnerMessageStream>
    </div>
  );
}
