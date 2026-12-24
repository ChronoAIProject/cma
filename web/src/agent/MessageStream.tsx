import { AsyncStatus } from '../ui/AsyncStatus';
import { isFocusAvailable, recoverFocus } from '../ui/plate';
import { useRetainedOutput, type RetainedOutputAccess } from './useRetainedOutput';
import {
  Fragment,
  useCallback,
  useContext,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { FocusEvent, ReactNode, Ref } from 'react';
import type { TaskAcceptance } from '@cma/client';
import type { ApprovalDecision } from './controller';
import type { ConversationState } from './conversation';
import { StreamEntry, type ReplyFooterMode } from './StreamEntry';
import { createStreamTimeline, messageStreamKey, optimisticStreamKey } from './streamTimeline';
import { OptimisticMessageRow } from './OptimisticMessageRow';
import { ActivityDialog } from './ActivityDialog';
import { activityReturnFocus, activityReview, visibleActivityTrigger } from './activityReview';
import { ActivityTrigger } from './Thinking';
import type { OptimisticMessage } from './optimisticMessages';
import type { AgentViewPosition } from './viewPosition';
import { useConversationScroll } from './useConversationScroll';
import { messageAuthor, type MessageUser } from './MessageIdentity';
import { useMessageArrival } from './messageArrival';
import { ActiveThinking } from './ActiveThinking';
import { isIncompleteReplyNotice } from './liveRecovery';
import timeline from './TurnLayout.module.css';
import styles from './AgentSurfaceStates.module.css';
import type { MessageFeedbackControls } from './useMessageFeedback';
import { Button } from '../ui/Button';
import { MessageMediaContext, type MessageMediaAccess } from './mediaSources';
import { AnswerDeliveryContext, type AnswerDeliveryScope } from './answerDeliveries';
import { ConversationEmpty } from './ConversationEmpty';
import type { ResourceStatus } from '../vocabulary/status';
import { acceptanceForTurn } from './taskAcceptance';
import { currentExternalApproval } from './externalApproval';
import { TurnRetryAction } from './TurnRetryAction';
import { turnStatus, type TurnAvailability } from './turnPresentation';
import { stopNeedsAttention, type StopDisplay } from './transport/stopPresentation';
import { AccessConversation, AccessNotifications } from './AgentAccessRequests';
import { AccessOutcome } from './AccessRequestPresentation';
import { AccessReceipt, AccessSuccessNotice } from './AccessConversationNotice';
import { accessNotificationRows, isAccessNotificationMessage } from './externalEventMessage';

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
  readonly emptyMessage?: string;
  /** The Agent's recorded status, which poses the empty conversation's character. */
  readonly agentStatus?: ResourceStatus;
  readonly optimisticMessages?: readonly OptimisticMessage[];
  readonly pendingInput?: boolean;
  readonly viewPosition?: AgentViewPosition;
  readonly historyLoading?: boolean;
  /** Supplied by the owner view, which also renders the turn clock. */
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
  emptyMessage = 'Tell the Agent what you need in your own words, for example “Compare three project management tools for a small team.”',
  agentStatus,
  optimisticMessages,
  pendingInput = false,
  viewPosition,
  historyLoading = false,
  showLiveCommands,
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
  const [{ project: projectTimeline }] = useState(createStreamTimeline);
  const retained = useRetainedOutput(retainedOutput, conversation);
  const activityId = useId();
  const [selectedActivity, setSelectedActivity] = useState<{
    runId?: string;
    incarnation?: string;
  }>();
  const { items, continued, tail, toolCallsByTurn } = projectTimeline(
    retained.conversation,
    historyOnly ? undefined : optimisticMessages,
  );
  const activityStatus = turnStatus(
    conversation,
    turnAvailability,
    stopping || stopPresentation !== undefined,
  );
  const liveActivityRun = activityStatus === 'covered' ? undefined : activeRunId;
  const triggerId = (runId: string | undefined) =>
    `${activityId}-${encodeURIComponent(runId ?? '')}`;
  const endRef = useConversationScroll(viewPosition, historyLoading);
  const getActivityHeader = useCallback(
    () => endRef.current?.closest('.agent-surface')?.querySelector('.agent-toolbar__status'),
    [endRef],
  );
  const activityFallback = useCallback(() => {
    const end = endRef.current;
    const composer = end
      ?.closest('.agent-surface')
      ?.querySelector<HTMLTextAreaElement>('#agent-message');
    return composer && !composer.readOnly && isFocusAvailable(composer)
      ? composer
      : (end?.closest<HTMLElement>('.agent-surface__conversation') ?? null);
  }, [endRef]);
  const pendingReviewFocus = useRef<string | undefined>(undefined);
  const focusedLiveActivity = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    const focused = focusedLiveActivity.current;
    if (focused !== undefined && focused !== liveActivityRun) {
      focusedLiveActivity.current = undefined;
      const active = document.activeElement;
      const trigger = document.getElementById(`${activityId}-${encodeURIComponent(focused)}`);
      if (
        active instanceof HTMLElement &&
        active !== document.body &&
        active !== trigger &&
        isFocusAvailable(active)
      )
        return;
      recoverFocus(visibleActivityTrigger(trigger) ?? activityFallback(), { preventScroll: true });
    }
  }, [activityId, activityFallback, liveActivityRun]);
  const rememberActivityFocus = useCallback(() => {
    focusedLiveActivity.current = liveActivityRun;
  }, [liveActivityRun]);
  const forgetActivityFocus = useCallback((event: FocusEvent) => {
    if (event.relatedTarget && event.relatedTarget !== document.body)
      focusedLiveActivity.current = undefined;
  }, []);
  const activityTrigger = (runId: string | undefined, live = false) => (
    <ActivityTrigger
      id={triggerId(runId)}
      open={selectedActivity !== undefined && selectedActivity.runId === runId}
      onOpen={() => {
        pendingReviewFocus.current = undefined;
        setSelectedActivity({ runId, incarnation: conversation.agentIncarnation });
      }}
      onFocus={live ? rememberActivityFocus : undefined}
      onBlur={live ? forgetActivityFocus : undefined}
    />
  );
  const turnReview =
    selectedActivity && !historyOnly
      ? activityReview(conversation, selectedActivity.runId)
      : undefined;
  const stopReviewKey =
    liveActivityRun !== undefined && stopNeedsAttention(stopPresentation)
      ? `stop:${liveActivityRun}`
      : undefined;
  const review =
    selectedActivity &&
    stopReviewKey &&
    liveActivityRun !== selectedActivity.runId &&
    turnReview?.runId !== liveActivityRun
      ? {
          key: stopReviewKey,
          message:
            stopPresentation?.phase === 'delivery-failed'
              ? 'Current turn: Stop failed'
              : 'Current turn: Stop pending',
        }
      : turnReview;
  const reviewId = (key: string) => `${activityId}-review-${encodeURIComponent(key)}`;
  const selectedTools = selectedActivity && toolCallsByTurn.get(selectedActivity.runId);
  const selectedActivityIsLive =
    liveActivityRun !== undefined && liveActivityRun === selectedActivity?.runId;
  if (
    selectedActivity &&
    (selectedActivity.incarnation !== conversation.agentIncarnation ||
      (!selectedTools && !selectedActivityIsLive && !review))
  )
    setSelectedActivity(undefined);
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
  const access = useContext(AccessConversation);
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

  return (
    <MessageResources media={mediaAccess} deliverables={deliveryAccess}>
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
            ) : entry.kind === 'tool' ? (
              <Fragment key={messageStreamKey(entry)}>
                {liveActivityRun !== undefined && entry.item.runId === liveActivityRun
                  ? null
                  : activityTrigger(entry.item.runId)}
              </Fragment>
            ) : entry.kind === 'recovery' &&
              isIncompleteReplyNotice(entry.item) &&
              entry.item.runId !== undefined &&
              conversation.turnOutcomes?.[entry.item.runId] === 'interrupted' &&
              interruptedReplies.has(entry.item.runId) ? null : (
              <Fragment key={messageStreamKey(entry)}>
                <StreamEntry
                  retained={historyOnly}
                  entry={entry}
                  reviewId={
                    entry.kind === 'approval' || entry.kind === 'recovery'
                      ? reviewId(messageStreamKey(entry))
                      : undefined
                  }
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
        {access?.request?.status === 'denied' ? <AccessOutcome status="denied" /> : null}
        {children}
        {access?.request && !historyOnly ? (
          <AccessSuccessNotice
            key={JSON.stringify([access.scope, access.request.id])}
            status={access.request.status}
            observing={access.request.status === 'pending' && !access.submittingApproval}
            historyLoading={historyLoading}
            conversation={conversation}
            receiptDisplayed={[...accessRows.values()].some(
              ({ requestId }) => requestId === access.request?.id,
            )}
          />
        ) : null}
        <div ref={endRef} />
      </Transcript>
      {selectedActivity ? (
        <ActivityDialog
          tools={selectedTools ?? []}
          conversation={retained.conversation}
          activeRunId={activeRunId === selectedActivity.runId ? activeRunId : undefined}
          getActivityHeader={showLiveCommands === undefined ? undefined : getActivityHeader}
          stopPresentation={
            activeRunId !== undefined && activeRunId === selectedActivity.runId
              ? stopPresentation
              : undefined
          }
          stopConfirmed={activityStatus === 'stopping'}
          review={
            review && {
              key: review.key,
              message: review.message,
              onReview: () => {
                pendingReviewFocus.current = reviewId(review.key);
                setSelectedActivity(undefined);
              },
            }
          }
          onClose={() => setSelectedActivity(undefined)}
          getActivityTrigger={() => document.getElementById(triggerId(selectedActivity.runId))}
          getReturnFocus={() =>
            activityReturnFocus(
              triggerId(selectedActivity.runId),
              pendingReviewFocus.current,
              activityFallback,
            )
          }
        />
      ) : null}
      {historyOnly ? null : (
        <ActiveThinking
          conversation={conversation}
          status={activityStatus}
          stopPresentation={stopPresentation}
          stopReviewId={stopReviewKey ? reviewId(stopReviewKey) : undefined}
          activityTrigger={
            liveActivityRun === undefined ? undefined : activityTrigger(liveActivityRun, true)
          }
        />
      )}
      {!historyOnly && turnCompleted ? (
        <AsyncStatus as="span" className="sr-only" kind="complete" message="Turn completed." />
      ) : null}
    </MessageResources>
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
    <div className={`agent-surface__conversation ${timeline.history}`} tabIndex={-1}>
      {messages}
    </div>
  );
}

function MessageResources({
  children,
  media,
  deliverables,
}: {
  readonly children: ReactNode;
  readonly media?: MessageMediaAccess;
  readonly deliverables?: AnswerDeliveryScope;
}) {
  return (
    <AnswerDeliveryContext.Provider value={deliverables}>
      <MessageMediaContext.Provider value={media}>{children}</MessageMediaContext.Provider>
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
