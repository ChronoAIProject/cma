import { useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { PressButton } from '../ui/Button';
import { Disclosure, DisclosurePanel } from '../ui/Disclosure';
import { IconChevronRightOutline14 } from '../ui/icons';
import { AccessOutcome } from './AccessRequestPresentation';
import type { AgentAccessRequest } from './accessRequests';
import type { AccessNotice } from './externalEventMessage';
import { MessageFooter } from './MessageFooter';
import type { ConversationMessage, ConversationState } from './model';
import timeline from './TurnLayout.module.css';

export function AccessSuccessNotice({
  status,
  observing,
  historyLoading,
  conversation,
  receiptDisplayed,
}: {
  readonly status: AgentAccessRequest['status'];
  readonly observing: boolean;
  readonly historyLoading: boolean;
  readonly conversation: ConversationState;
  readonly receiptDisplayed: boolean;
}) {
  const last = conversation.messages.at(-1);
  const activity = JSON.stringify([last?.renderKey ?? last?.id, conversation.latestTurnId]);
  // An approval already in progress on mount has no known conversation boundary.
  const [approvalActivity, setApprovalActivity] = useState<string>();
  if (observing && !historyLoading && approvalActivity !== activity) {
    setApprovalActivity(activity);
  } else if (
    !observing &&
    approvalActivity !== undefined &&
    (receiptDisplayed || (!historyLoading && approvalActivity !== activity))
  ) {
    setApprovalActivity(undefined);
  }
  if (status !== 'succeeded' || historyLoading || receiptDisplayed || approvalActivity !== activity)
    return null;
  return (
    <div className={timeline.accessSuccessSlot}>
      <AccessOutcome status="succeeded" />
    </div>
  );
}

export function AccessReceipt({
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
