import { AsyncStatus } from '../ui/AsyncStatus';
import { useRetainedOutput, type RetainedOutputAccess } from './useRetainedOutput';
import { Fragment, useContext, useId, useMemo, useRef, useState } from 'react';
import type { ReactNode, Ref } from 'react';
import type { TaskAcceptance } from '@cma/client';
import type { ApprovalDecision } from './controller';
import type { ConversationState } from './conversation';
import { StreamEntry, type ReplyFooterMode } from './StreamEntry';
import { createStreamTimeline, messageStreamKey, optimisticStreamKey } from './streamTimeline';
import { OptimisticMessageRow } from './OptimisticMessageRow';
import { LiveCommandRow, ToolCallDialog, ToolCallGroup } from './ToolCallRows';
import type { ConversationMessage, ToolCall } from './model';
import { toolOutcome } from './toolStatus';
import type { OptimisticMessage } from './optimisticMessages';
import type { AgentViewPosition } from './viewPosition';
import { useConversationScroll } from './useConversationScroll';
import { messageAuthor, type MessageUser } from './MessageIdentity';
import { useMessageArrival } from './messageArrival';
import { ActiveThinking } from './ActiveThinking';
import { isIncompleteReplyNotice } from './liveRecovery';
import timeline from './TurnLayout.module.css';
import styles from './AgentSurfaceStates.module.css';
import { MessageFooter } from './MessageFooter';
import type { MessageFeedbackControls } from './useMessageFeedback';
import { Button, PressButton } from '../ui/Button';
import { Disclosure, DisclosurePanel } from '../ui/Disclosure';
import { IconChevronRightOutline14 } from '../ui/icons';
import { MessageMediaContext, type MessageMediaAccess } from './mediaSources';
import { AnswerDeliveryContext, type AnswerDeliveryScope } from './answerDeliveries';
import { ConversationEmpty } from './ConversationEmpty';
import type { ResourceStatus } from '../vocabulary/status';
import { acceptanceForTurn } from './taskAcceptance';
import { currentExternalApproval } from './externalApproval';
import { TurnRetryAction } from './TurnRetryAction';
import { turnStatus, type TurnAvailability } from './turnPresentation';
import type { StopDisplay } from './transport/stopPresentation';
import { AccessNotifications, DisplayedAccessNotices } from './AgentAccessRequests';
import {
  accessNotificationRows,
  isAccessNotificationMessage,
  type AccessNotice,
} from './externalEventMessage';

interface MessageStreamProps {
  readonly retained?: boolean;
  readonly conversation: ConversationState;
  readonly taskAcceptance?: TaskAcceptance;
  readonly onTaskDeliveryConfirmed?: () => void;
  readonly retainedOutput?: RetainedOutputAccess;
  readonly approvalBusy?: boolean;
  readonly approvalReadOnly?: boolean;
  readonly onApproval: (id: string, decision: ApprovalDecision) => void;
  readonly onReviewRetry?: (input: string) => void;
  readonly children?: ReactNode;
  readonly afterMessage?: { readonly id: string; readonly content: ReactNode };
  readonly emptyMessage?: string;
  /** The Agent's recorded status, which poses the empty conversation's character. */
  readonly agentStatus?: ResourceStatus;
  readonly optimisticMessages?: readonly OptimisticMessage[];
  readonly pendingInput?: boolean;
  readonly viewPosition?: AgentViewPosition;
  readonly historyLoading?: boolean;
  readonly showLiveCommands?: boolean;
  readonly user?: MessageUser;
  readonly unknownUserName?: string;
  readonly arrivalsEnabled?: boolean;
  readonly feedback?: MessageFeedbackControls;
  readonly media?: MessageMediaAccess;
  readonly deliverables?: AnswerDeliveryScope;
  /** Local interrupt admission is pending; terminal state still comes from the event stream. */
  readonly stopping?: boolean;
  readonly stopPresentation?: StopDisplay;
  readonly turnAvailability?: TurnAvailability;
}

export function MessageStream({
  retained: historyOnly = false,
  conversation,
  taskAcceptance,
  onTaskDeliveryConfirmed,
  retainedOutput,
  approvalBusy = false,
  approvalReadOnly = false,
  onApproval,
  onReviewRetry,
  children,
  afterMessage,
  emptyMessage = 'Tell the Agent what you need in your own words, for example “Compare three project management tools for a small team.”',
  agentStatus,
  optimisticMessages,
  pendingInput = false,
  viewPosition,
  historyLoading = false,
  showLiveCommands = false,
  user,
  unknownUserName,
  arrivalsEnabled = true,
  feedback,
  media,
  deliverables,
  stopping = false,
  stopPresentation,
  turnAvailability,
}: MessageStreamProps) {
  const activeRunId = historyOnly ? undefined : conversation.activeRunId;
  const latestTurnId = conversation.latestTurnId;
  const lastMessage = conversation.messages.at(-1);
  // A newly admitted message can be visible before its turn starts.
  const turnCompleted =
    activeRunId === undefined &&
    (turnAvailability === undefined || turnAvailability === 'available') &&
    !historyLoading &&
    !pendingInput &&
    !optimisticMessages?.some((message) => message.state !== 'not_sent') &&
    !(lastMessage?.role === 'user' && lastMessage.runId !== latestTurnId) &&
    latestTurnId !== undefined &&
    conversation.turnOutcomes?.[latestTurnId] === 'completed';
  const { agentId: deliveryAgent, viewerId } = deliverables ?? {};
  const live = deliverables && 'client' in deliverables ? deliverables : undefined;
  const sourceId = deliverables && 'kind' in deliverables ? deliverables.sourceId : undefined;
  const { client: deliveryClient, authority } = live ?? {};
  const deliveryAccess = useMemo(
    () =>
      deliveryAgent && viewerId
        ? deliveryClient
          ? { agentId: deliveryAgent, viewerId, client: deliveryClient, authority }
          : sourceId !== undefined
            ? { kind: 'rechecking' as const, agentId: deliveryAgent, viewerId, sourceId }
            : undefined
        : undefined,
    [deliveryAgent, viewerId, deliveryClient, authority, sourceId],
  );
  const [{ project: projectTimeline, keepLiveCommand }] = useState(createStreamTimeline);
  const retained = useRetainedOutput(retainedOutput, conversation);
  const [selectedTool, setSelectedTool] = useState<Pick<ToolCall, 'id' | 'runId'>>();
  const detailsTriggerId = useId();
  const detailsReturnTarget = useRef<HTMLElement | null>(null);
  const detailsTool = selectedTool
    ? retained.conversation.toolCalls.find(
        (tool) =>
          tool.id === selectedTool.id &&
          tool.runId === selectedTool.runId &&
          toolOutcome(tool, activeRunId) !== 'running',
      )
    : undefined;
  if (selectedTool && !detailsTool) setSelectedTool(undefined);
  const toolDetails = useMemo(
    () => ({
      selectedId: detailsTool?.id,
      triggerId: detailsTriggerId,
      onOpen: (tool: ToolCall) => {
        detailsReturnTarget.current = null;
        setSelectedTool({ id: tool.id, runId: tool.runId });
      },
    }),
    [detailsTool?.id, detailsTriggerId],
  );
  const { items, continued, tail } = projectTimeline(
    retained.conversation,
    showLiveCommands && !historyOnly,
    historyOnly ? undefined : optimisticMessages,
  );
  const pendingStopRun = stopping || stopPresentation !== undefined ? activeRunId : undefined;
  const interruptedReplies = new Map<string, string>();
  for (const entry of items) {
    if (entry.kind !== 'message') continue;
    const { item } = entry;
    if (
      item.role === 'assistant' &&
      !item.livePrefixUnverified &&
      item.runId !== undefined &&
      (item.runId === pendingStopRun || conversation.turnOutcomes?.[item.runId] === 'interrupted')
    )
      interruptedReplies.set(item.runId, item.id);
  }
  const accessRequests = useContext(AccessNotifications);
  const accessRows = useMemo(
    () =>
      accessNotificationRows(
        conversation.messages,
        historyOnly ? undefined : accessRequests,
        historyLoading,
      ),
    [conversation.messages, historyLoading, historyOnly, accessRequests],
  );
  const waitingForApproval = currentExternalApproval(conversation) !== undefined;
  const liveNotices = conversation.recovery.filter(
    (notice) =>
      notice.clearsOn !== undefined && (!notice.discardedReply || notice.runId === activeRunId),
  );
  const verdictOnPlan =
    taskAcceptance !== undefined &&
    items.some(
      (entry) => entry.kind === 'plan' && acceptanceForTurn(taskAcceptance, entry.item.runId),
    );
  const { agentId, files, workingDirectory } = media ?? {};
  const mediaAccess = useMemo(
    () =>
      agentId === undefined || files === undefined
        ? undefined
        : { agentId, files, workingDirectory },
    [agentId, files, workingDirectory],
  );
  const streamRef = useMessageArrival(conversation, optimisticMessages, arrivalsEnabled);
  const author = messageAuthor('user', user, unknownUserName);
  const endRef = useConversationScroll(viewPosition, historyLoading);

  return (
    <MessageResources media={mediaAccess} deliverables={deliveryAccess} accessNotices={accessRows}>
      <Transcript historyOnly={historyOnly} streamRef={streamRef}>
        {!historyLoading &&
        items.length === 0 &&
        !optimisticMessages?.length &&
        activeRunId === undefined ? (
          <ConversationEmpty message={emptyMessage} status={agentStatus} />
        ) : null}
        {[
          ...items.map((entry) =>
            entry.kind === 'optimistic' ? (
              <Fragment key={messageStreamKey(entry)}>
                <OptimisticMessageRow message={entry.item} author={author} />
              </Fragment>
            ) : entry.kind === 'message' && isAccessNotificationMessage(entry.item) ? (
              <AccessReceipt
                key={messageStreamKey(entry)}
                message={entry.item}
                notice={accessRows.get(entry.item.id)}
              />
            ) : entry.kind === 'command' ? (
              <LiveCommandRow
                key={messageStreamKey(entry)}
                tool={entry.item}
                activeRunId={activeRunId}
                onInteract={keepLiveCommand}
              />
            ) : entry.kind === 'tools' || entry.kind === 'tool' ? (
              <ToolCallGroup
                key={entry.kind === 'tools' ? entry.id : `tools:${entry.item.id}`}
                group={
                  entry.kind === 'tools'
                    ? entry
                    : {
                        kind: 'tools',
                        id: `tools:${entry.item.id}`,
                        items: [entry.item],
                        failed: entry.item.status === 'failed',
                      }
                }
                activeRunId={activeRunId}
                details={toolDetails}
              />
            ) : entry.kind === 'recovery' &&
              isIncompleteReplyNotice(entry.item) &&
              entry.item.runId !== undefined &&
              conversation.turnOutcomes?.[entry.item.runId] === 'interrupted' &&
              interruptedReplies.has(entry.item.runId) ? null : (
              <Fragment key={messageStreamKey(entry)}>
                <StreamEntry
                  retained={historyOnly}
                  entry={entry}
                  approvalBusy={approvalBusy}
                  approvalReadOnly={
                    approvalReadOnly ||
                    (entry.kind === 'approval' &&
                      entry.item.source === 'external' &&
                      conversation.externalApprovalProjection?.reviewOrigin !== undefined &&
                      !conversation.externalApprovalProjection.canReview)
                  }
                  onApproval={onApproval}
                  activeRunId={activeRunId}
                  footerMode={
                    entry.kind === 'message' ? replyFooterMode(entry.item, conversation) : undefined
                  }
                  interruption={
                    entry.kind === 'message' &&
                    entry.item.runId !== undefined &&
                    interruptedReplies.get(entry.item.runId) === entry.item.id
                      ? entry.item.runId === pendingStopRun
                        ? 'pending'
                        : 'confirmed'
                      : undefined
                  }
                  approvalActive={
                    entry.kind === 'approval' &&
                    entry.item.source === 'external' &&
                    entry.item.runId === activeRunId &&
                    conversation.turnOutcomes?.[entry.item.runId] === undefined
                  }
                  approvalReviewPolicy={conversation.externalApprovalReviewPolicy}
                  recoveryAction={
                    entry.kind === 'recovery' ? (
                      <TurnRetryAction
                        conversation={conversation}
                        notice={entry.item}
                        onPrepare={approvalReadOnly ? undefined : onReviewRetry}
                      />
                    ) : undefined
                  }
                  taskAcceptance={
                    entry.kind === 'message' || entry.kind === 'plan'
                      ? acceptanceForTurn(taskAcceptance, entry.item.runId)
                      : undefined
                  }
                  verdictOnAnswer={!verdictOnPlan}
                  onTaskDeliveryConfirmed={onTaskDeliveryConfirmed}
                  planOutcome={
                    entry.kind === 'plan' && entry.item.runId !== undefined
                      ? conversation.turnOutcomes?.[entry.item.runId]
                      : undefined
                  }
                  user={user}
                  unknownUserName={unknownUserName}
                  feedback={feedback}
                  continued={entry.kind === 'message' && continued.has(entry.item.id)}
                />
                {entry.kind === 'message' && entry.item.id === afterMessage?.id
                  ? afterMessage.content
                  : null}
              </Fragment>
            ),
          ),
          <div key="live-recovery" className="message-stream__live-recovery-slot">
            {(waitingForApproval ? liveNotices.slice(-1) : liveNotices).map((notice) => (
              <AsyncStatus
                className="message__delivery"
                kind="refresh"
                message={notice.title}
                key={notice.id}
              />
            ))}
          </div>,
          ...(tail?.map((message) => (
            <Fragment key={optimisticStreamKey(message)}>
              <OptimisticMessageRow message={message} author={author} />
            </Fragment>
          )) ?? []),
        ]}
        {retained.error ? (
          <div className="message-footer__error">
            <AsyncStatus as="span" kind="refresh" message={retained.error} />
            <Button size="sm" variant="ghost" onClick={retained.retry}>
              Retry retained output
            </Button>
          </div>
        ) : null}
        {children}
        <div ref={endRef} />
      </Transcript>
      {detailsTool ? (
        <ToolCallDialog
          tool={detailsTool}
          onClose={() => {
            detailsReturnTarget.current = document.getElementById(detailsTriggerId);
            setSelectedTool(undefined);
          }}
          getReturnFocus={() => detailsReturnTarget.current}
        />
      ) : null}
      {historyOnly ? null : (
        <ActiveThinking
          conversation={conversation}
          status={turnStatus(
            conversation,
            turnAvailability,
            stopping || stopPresentation !== undefined,
          )}
          stopPresentation={stopPresentation}
        />
      )}
      {!historyOnly && turnCompleted ? (
        <AsyncStatus as="span" className="sr-only" kind="complete" message="Turn completed." />
      ) : null}
    </MessageResources>
  );
}

function AccessReceipt({
  message,
  notice,
}: {
  readonly message: ConversationMessage;
  readonly notice?: AccessNotice;
}) {
  if (notice) {
    return (
      <AsyncStatus
        as="p"
        live="polite"
        className="message__delivery"
        style={{ textAlign: 'center', overflowWrap: 'anywhere' }}
      >
        Access active · {notice.label}
      </AsyncStatus>
    );
  }

  return (
    <Disclosure className={timeline.accessReceipt}>
      {({ isExpanded }) => (
        <>
          <PressButton slot="trigger" size="responsive">
            <span className={timeline.accessReceiptChevron} aria-hidden="true">
              <IconChevronRightOutline14 size={14} />
            </span>
            Service access update
          </PressButton>
          <DisclosurePanel>
            {isExpanded && (
              <div className={timeline.accessReceiptContent}>
                <p>{message.content}</p>
                <MessageFooter
                  id={message.id}
                  content={message.content}
                  committed
                  userMessage
                  canVote={false}
                />
              </div>
            )}
          </DisclosurePanel>
        </>
      )}
    </Disclosure>
  );
}

function Transcript({
  historyOnly,
  streamRef,
  children,
}: {
  readonly historyOnly: boolean;
  readonly streamRef: Ref<HTMLDivElement>;
  readonly children: ReactNode;
}) {
  const messages = (
    <div
      className={`message-stream ${styles.conversationMessages}`}
      aria-live="polite"
      ref={streamRef}
    >
      {children}
    </div>
  );
  // The retired view already owns the scrollport for its loading and error states.
  return historyOnly ? (
    messages
  ) : (
    <div className={`agent-surface__conversation ${timeline.history}`}>{messages}</div>
  );
}

function MessageResources({
  children,
  media,
  deliverables,
  accessNotices,
}: {
  readonly children: ReactNode;
  readonly media?: MessageMediaAccess;
  readonly deliverables?: AnswerDeliveryScope;
  readonly accessNotices: ReadonlyMap<string, AccessNotice>;
}) {
  return (
    <AnswerDeliveryContext.Provider value={deliverables}>
      <MessageMediaContext.Provider value={media}>
        <DisplayedAccessNotices value={accessNotices}>{children}</DisplayedAccessNotices>
      </MessageMediaContext.Provider>
    </AnswerDeliveryContext.Provider>
  );
}

function replyFooterMode(
  message: ConversationState['messages'][number],
  conversation: ConversationState,
): ReplyFooterMode {
  if (message.role === 'user') return 'copy';
  const outcome =
    message.runId === undefined ? undefined : conversation.turnOutcomes?.[message.runId];
  if (
    message.liveOnly ||
    message.status === 'streaming' ||
    (message.runId !== undefined &&
      message.runId === conversation.activeRunId &&
      outcome === undefined)
  )
    return 'hidden';
  return message.finalAnswer && outcome !== 'failed' && outcome !== 'interrupted'
    ? 'final'
    : 'copy';
}
