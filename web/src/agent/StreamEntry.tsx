import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { memo, useId, type ReactNode } from 'react';
import type { ApprovalDecision } from './controller';
import {
  IconChevronRightOutline14,
  IconRightUpOutline16,
  IconThinkOutline16,
  IconWarningOutline16,
} from '../ui/icons';
import { Disclosure, DisclosurePanel, DisclosureTrigger } from '../ui/Disclosure';
import { Link } from '../ui/Link';
import { MessageContent } from './MessageContent';
import { SignInCard } from './SignInCard';
import { ToolCallRow } from './ToolCallRows';
import { PlanCard } from './PlanCard';
import { ApprovalCard } from './ApprovalCard';
import { UserMessage } from './UserMessage';
import { presentUserMessage } from './attachments';
import { visibleUserMessage } from './externalEventMessage';
import { AssistantAvatar, messageAuthor, type MessageUser } from './MessageIdentity';
import { MessageFooter } from './MessageFooter';
import type { MessageFeedbackControls } from './useMessageFeedback';
import type { Entry } from './timeline';
import { AnswerDeliverables } from './AnswerDeliverables';
import { answerProse } from './answerDeliveries';
import type { ConversationState, RecoveryNotice } from './model';
import type { TaskAcceptance } from '@cma/client';
import { taskAcceptanceLabel, taskAcceptanceReason } from './taskAcceptance';
import type { ExternalApprovalReviewPolicy } from './externalApproval';
import { useModelCreditsManagementUrl } from '../auth/context';
import { runFailureHeading, turnFailureCategory, type FailureMessage } from './failureMessage';
import { safeHttpUrl } from './mediaSources';
import { isIncompleteReplyNotice, replyIncomplete } from './liveRecovery';
import styles from './TurnLayout.module.css';
import footerStyles from './MessageFooter.module.css';
import cardStyles from './RunFailureCard.module.css';
import activityStyles from './Thinking.module.css';

export type ReplyFooterMode = 'hidden' | 'copy' | 'final';

function StreamEntryView({
  footerMode = 'copy',
  interruption,
  retained = false,
  entry,
  reviewId,
  approvalBusy,
  hideApprovalCharacter,
  approvalReadOnly = false,
  onApproval,
  activeRunId,
  approvalActive,
  approvalReviewPolicy,
  recoveryAction,
  planOutcome,
  taskAcceptance,
  verdictOnAnswer,
  onTaskDeliveryConfirmed,
  user,
  unknownUserName,
  feedback,
  continued = false,
}: {
  readonly footerMode?: ReplyFooterMode;
  readonly interruption?: 'pending' | 'confirmed';
  readonly retained?: boolean;
  readonly entry: Entry;
  readonly reviewId?: string;
  readonly approvalBusy: boolean;
  readonly hideApprovalCharacter?: boolean;
  readonly approvalReadOnly?: boolean;
  readonly onApproval: (id: string, decision: ApprovalDecision) => void;
  /** Only the active turn can still be running a call. */
  readonly activeRunId?: string;
  readonly approvalActive?: boolean;
  readonly approvalReviewPolicy?: ExternalApprovalReviewPolicy;
  readonly recoveryAction?: ReactNode;
  readonly planOutcome?: NonNullable<ConversationState['turnOutcomes']>[string];
  readonly taskAcceptance?: TaskAcceptance;
  readonly verdictOnAnswer?: boolean;
  readonly onTaskDeliveryConfirmed?: () => void;
  readonly user?: MessageUser;
  readonly unknownUserName?: string;
  readonly feedback?: MessageFeedbackControls;
  /** The previous message has the same author, so this one does not repeat the identity. */
  readonly continued?: boolean;
}) {
  if (entry.kind === 'message') {
    const message = entry.item;
    if (message.role === 'assistant' && message.livePrefixUnverified) return null;
    const userMessage =
      message.role === 'user'
        ? presentUserMessage(
            message.retainedPartial ? message.content : visibleUserMessage(message.content),
          )
        : undefined;
    const committed =
      !message.liveOnly && message.status !== 'streaming' && /^event:[1-9]\d*$/.test(message.id);
    const canDeliver = footerMode === 'final' && message.finalAnswer === true && committed;
    const assistant = message.role === 'assistant';
    const canVote =
      assistant && canDeliver && feedback !== undefined && !retained && !message.retainedPartial;
    const intermediate = assistant && footerMode === 'copy';
    const delivery =
      message.role === 'assistant' && !message.retainedPartial
        ? answerProse(message.content, message.status === 'streaming')
        : { content: message.content, references: 0 };
    const author = messageAuthor(message.role, user, unknownUserName);
    const verdict = canDeliver && verdictOnAnswer ? taskAcceptanceLabel(taskAcceptance) : undefined;
    const footer =
      footerMode === 'hidden' ? null : (
        <MessageFooter
          id={message.id}
          userMessage={userMessage !== undefined}
          canVote={canVote}
          at={message.at}
          content={userMessage?.copyText ?? delivery.content}
          committed={committed}
          feedback={feedback}
        />
      );
    return (
      <article
        className={`message message--${message.role}${intermediate ? ` ${footerStyles.intermediate}` : ''}`}
        aria-label={author}
        data-streaming={!retained && message.status === 'streaming' ? '' : undefined}
        data-message-key={`message:${message.id}`}
      >
        {message.role === 'assistant' ? <AssistantAvatar continued={continued} /> : null}
        <div className="message__body">
          {!continued && (message.role === 'assistant' || unknownUserName !== undefined) ? (
            <span className="message__role">{author}</span>
          ) : null}
          {message.retainedPartial ? (
            <p className="message__delivery">Retained partial output · Failed turn</p>
          ) : null}
          {userMessage !== undefined ? (
            <UserMessage message={userMessage} />
          ) : (
            <MessageContent
              content={delivery.content}
              streaming={!retained && message.status === 'streaming'}
            />
          )}
          {canDeliver && delivery.references ? (
            <AnswerDeliverables
              answerId={message.id}
              references={delivery.references}
              taskAcceptance={taskAcceptance}
              onTaskDeliveryConfirmed={onTaskDeliveryConfirmed}
            />
          ) : null}
          {verdict ? (
            <AsyncStatus as="p" live="polite" className="message__delivery">
              {[verdict, taskAcceptanceReason(taskAcceptance)].filter(Boolean).join(' · ')}
            </AsyncStatus>
          ) : null}
          {message.retainedPartial?.loading ? (
            <AsyncStatus as="p" live="polite" className="message__delivery">
              Loading retained output…
            </AsyncStatus>
          ) : null}
          {message.retainedPartial?.error ? (
            <AsyncStatus live="polite" className="message-footer__error">
              <span>{message.retainedPartial.error}</span>
              <Button size="sm" variant="ghost" onClick={message.retainedPartial.retry}>
                Retry retained output
              </Button>
            </AsyncStatus>
          ) : null}
          {interruption ? (
            <div className={styles.replyBoundary}>
              {interruption === 'confirmed' ? <IncompleteReply /> : null}
              {footer}
            </div>
          ) : (
            footer
          )}
        </div>
      </article>
    );
  }
  if (entry.kind === 'reasoning') {
    const reasoning = entry.item;
    return (
      <details className="agent-event">
        <summary>
          <IconThinkOutline16 />
          Reasoning<span>{reasoning.status === 'streaming' ? 'Thinking' : 'Complete'}</span>
        </summary>
        <p>{reasoning.content}</p>
      </details>
    );
  }
  if (entry.kind === 'tool') return <ToolCallRow tool={entry.item} activeRunId={activeRunId} />;
  if (entry.kind === 'plan')
    return (
      <PlanCard
        plan={entry.item}
        active={entry.item.runId !== undefined && entry.item.runId === activeRunId}
        outcome={planOutcome}
        taskAcceptance={taskAcceptance}
      />
    );
  if (entry.kind === 'recovery') {
    const notice = entry.item;
    if (notice.clearsOn !== undefined)
      return (
        <AsyncStatus as="p" live="polite" className="message__delivery">
          {notice.title}
        </AsyncStatus>
      );
    if (notice.id.startsWith('sign-in:') || notice.id === 'live-sign-in')
      return <SignInCard notice={notice} />;
    if (isIncompleteReplyNotice(notice)) return <IncompleteReply />;
    return notice.technicalDetails === undefined ? (
      <RecoveryDetails notice={notice} action={recoveryAction} reviewId={reviewId} />
    ) : (
      <RunFailureCard
        details={notice.technicalDetails}
        guidance={notice.detail}
        reviewId={reviewId}
      >
        {recoveryAction}
      </RunFailureCard>
    );
  }
  return (
    <ApprovalCard
      approval={entry.item}
      reviewId={reviewId}
      busy={approvalBusy}
      hideCharacter={hideApprovalCharacter}
      readOnly={approvalReadOnly}
      onApproval={onApproval}
      active={approvalActive}
      reviewPolicy={approvalReviewPolicy}
    />
  );
}

function IncompleteReply() {
  return (
    <AsyncStatus as="p" live="polite" className={styles.incompleteReply}>
      <IconWarningOutline16 aria-hidden="true" />
      {replyIncomplete}
    </AsyncStatus>
  );
}

function RecoveryDetails({
  notice,
  action,
  reviewId,
}: {
  notice: RecoveryNotice;
  action?: ReactNode;
  reviewId?: string;
}) {
  const url = safeHttpUrl(notice.url);
  return (
    <AsyncStatus live="polite" className="message-stream__recovery">
      <IconWarningOutline16 aria-hidden="true" />
      <div>
        <strong
          className={reviewId ? activityStyles.reviewTarget : undefined}
          id={reviewId}
          tabIndex={reviewId ? -1 : undefined}
        >
          {notice.title}
        </strong>
        <p>{notice.detail}</p>
        {notice.nextStep === undefined ? null : <p>{notice.nextStep}</p>}
        {action}
        {notice.code === undefined ? null : <code>{notice.code}</code>}
        {url === undefined ? null : (
          <a href={url} target="_blank" rel="noreferrer noopener">
            Continue sign in <IconRightUpOutline16 />
          </a>
        )}
      </div>
    </AsyncStatus>
  );
}

function RunFailureCard({
  details,
  guidance,
  reviewId,
  children,
}: {
  readonly details: NonNullable<FailureMessage['technicalDetails']>;
  readonly guidance: string;
  readonly reviewId?: string;
  readonly children?: ReactNode;
}) {
  const generatedTitleId = useId();
  const titleId = reviewId ?? generatedTitleId;
  const creditsUrl = useModelCreditsManagementUrl();
  const creditsLabel = 'Check credits in NyxID';
  const url =
    details.category === 'insufficient_credits' ? creditsManagementPage(creditsUrl) : undefined;
  return (
    <article className={cardStyles.card} aria-labelledby={titleId}>
      <span aria-hidden="true" className={cardStyles.icon}>
        <IconWarningOutline16 />
      </span>
      <div className={cardStyles.copy}>
        <h2
          className={
            reviewId ? `${cardStyles.title} ${activityStyles.reviewTarget}` : cardStyles.title
          }
          id={titleId}
          tabIndex={reviewId ? -1 : undefined}
        >
          {runFailureHeading(details.category)}
        </h2>
        <p className={cardStyles.guidance}>{guidance}</p>
        <div aria-live="off">
          {url === undefined ? null : (
            <Link
              className={cardStyles.credits}
              href={url}
              target="_blank"
              rel="noreferrer noopener"
              aria-label={`${creditsLabel} (opens in a new tab)`}
            >
              <span className={cardStyles.creditsLabel}>{creditsLabel}</span>
              <span className={cardStyles.actionIcon} aria-hidden="true">
                <IconRightUpOutline16 size={13} />
              </span>
            </Link>
          )}
          {children}
          <Disclosure className={cardStyles.details}>
            <DisclosureTrigger slot="trigger" className={cardStyles.trigger}>
              <span className={cardStyles.actionIcon} aria-hidden="true">
                <IconChevronRightOutline14 />
              </span>
              Details
            </DisclosureTrigger>
            <DisclosurePanel>
              <dl className={cardStyles.values}>
                <div className={cardStyles.entry}>
                  <dt>Category</dt>
                  <dd>{turnFailureCategory.label(details.category)}</dd>
                </div>
              </dl>
            </DisclosurePanel>
          </Disclosure>
        </div>
      </div>
    </article>
  );
}

function creditsManagementPage(value: string | undefined): string | undefined {
  const safeUrl = safeHttpUrl(value);
  if (safeUrl === undefined) return undefined;
  const url = new URL(safeUrl);
  return url.protocol === 'https:' && url.href === `${url.origin}/billing` ? url.href : undefined;
}

export const StreamEntry = memo(StreamEntryView, (previous, next) => {
  if (previous.retained !== next.retained) return false;
  if (previous.entry.kind !== next.entry.kind || previous.entry.item !== next.entry.item)
    return false;
  if (next.entry.kind === 'message')
    return (
      previous.footerMode === next.footerMode &&
      previous.interruption === next.interruption &&
      previous.user === next.user &&
      previous.unknownUserName === next.unknownUserName &&
      previous.feedback === next.feedback &&
      previous.taskAcceptance === next.taskAcceptance &&
      previous.verdictOnAnswer === next.verdictOnAnswer &&
      previous.onTaskDeliveryConfirmed === next.onTaskDeliveryConfirmed &&
      previous.continued === next.continued
    );
  if (next.entry.kind === 'tool') return previous.activeRunId === next.activeRunId;
  if (next.entry.kind === 'recovery') return previous.recoveryAction === next.recoveryAction;
  if (next.entry.kind === 'plan')
    return (
      previous.activeRunId === next.activeRunId &&
      previous.planOutcome === next.planOutcome &&
      previous.taskAcceptance === next.taskAcceptance
    );
  if (next.entry.kind === 'approval')
    return (
      previous.hideApprovalCharacter === next.hideApprovalCharacter &&
      previous.approvalBusy === next.approvalBusy &&
      previous.approvalReadOnly === next.approvalReadOnly &&
      previous.approvalActive === next.approvalActive &&
      previous.approvalReviewPolicy === next.approvalReviewPolicy &&
      previous.onApproval === next.onApproval
    );
  return true;
});
