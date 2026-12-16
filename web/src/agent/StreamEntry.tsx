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
import { isIncompleteReplyNotice } from './liveRecovery';
import styles from './TurnLayout.module.css';
import cardStyles from './RunFailureCard.module.css';

export type ReplyFooterMode = 'hidden' | 'copy' | 'final';

function StreamEntryView({
  footerMode = 'copy',
  retained = false,
  entry,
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
  readonly retained?: boolean;
  readonly entry: Entry;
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
    const unverifiedReply = message.role === 'assistant' && message.livePrefixUnverified === true;
    if (unverifiedReply && (message.runId === undefined || message.runId !== activeRunId))
      return null;
    const userMessage =
      message.role === 'user'
        ? presentUserMessage(
            message.retainedPartial ? message.content : visibleUserMessage(message.content),
          )
        : undefined;
    const canDeliver =
      footerMode === 'final' &&
      message.finalAnswer === true &&
      !message.liveOnly &&
      message.status !== 'streaming' &&
      /^event:[1-9]\d*$/.test(message.id);
    const delivery = unverifiedReply
      ? undefined
      : message.role === 'assistant' && !message.retainedPartial
        ? answerProse(message.content, message.status === 'streaming')
        : { content: message.content, references: 0 };
    const author = messageAuthor(message.role, user, unknownUserName);
    const verdict = canDeliver && verdictOnAnswer ? taskAcceptanceLabel(taskAcceptance) : undefined;
    return (
      <article
        className={`message message--${message.role}`}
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
          {delivery === undefined ? (
            <AsyncStatus as="p" live="polite" className="message__delivery">
              Partial reply · The beginning may be missing.
            </AsyncStatus>
          ) : userMessage !== undefined ? (
            <UserMessage message={userMessage} />
          ) : (
            <MessageContent
              content={delivery.content}
              streaming={!retained && message.status === 'streaming'}
            />
          )}
          {canDeliver && delivery?.references ? (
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
          {delivery === undefined || footerMode === 'hidden' ? null : (
            <MessageFooter
              id={message.id}
              showVotes={!retained && message.role === 'assistant' && !message.retainedPartial}
              canVote={footerMode === 'final'}
              at={message.at}
              content={userMessage?.copyText ?? delivery.content}
              committed={
                !message.liveOnly &&
                message.status !== 'streaming' &&
                /^event:[1-9]\d*$/.test(message.id)
              }
              feedback={feedback}
            />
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
    if (isIncompleteReplyNotice(notice))
      return (
        <AsyncStatus as="p" live="polite" className={styles.incompleteReply}>
          <IconWarningOutline16 aria-hidden="true" />
          {notice.title}
        </AsyncStatus>
      );
    return notice.technicalDetails === undefined ? (
      <RecoveryDetails notice={notice} action={recoveryAction} />
    ) : (
      <RunFailureCard details={notice.technicalDetails} guidance={notice.detail}>
        {recoveryAction}
      </RunFailureCard>
    );
  }
  return (
    <ApprovalCard
      approval={entry.item}
      busy={approvalBusy}
      hideCharacter={hideApprovalCharacter}
      readOnly={approvalReadOnly}
      onApproval={onApproval}
      active={approvalActive}
      reviewPolicy={approvalReviewPolicy}
    />
  );
}

function RecoveryDetails({ notice, action }: { notice: RecoveryNotice; action?: ReactNode }) {
  const url = safeHttpUrl(notice.url);
  return (
    <AsyncStatus live="polite" className="message-stream__recovery">
      <IconWarningOutline16 aria-hidden="true" />
      <div>
        <strong>{notice.title}</strong>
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
  children,
}: {
  readonly details: NonNullable<FailureMessage['technicalDetails']>;
  readonly guidance: string;
  readonly children?: ReactNode;
}) {
  const titleId = useId();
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
        <h2 className={cardStyles.title} id={titleId}>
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
                {details.httpStatus === undefined ? null : (
                  <div className={cardStyles.entry}>
                    <dt>HTTP status</dt>
                    <dd>{details.httpStatus}</dd>
                  </div>
                )}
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
      (!next.entry.item.livePrefixUnverified || previous.activeRunId === next.activeRunId) &&
      previous.footerMode === next.footerMode &&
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
