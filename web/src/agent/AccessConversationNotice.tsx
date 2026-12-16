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
  const turn = Number(conversation.latestTurnId);
  const sequence = Number.isSafeInteger(turn)
    ? Math.max(conversation.cursor, turn)
    : conversation.cursor;
  const liveProgress = conversation.lastLiveProgress ?? 0;
  // The replay cursor covers older pages even when their rows have yet to load.
  const [beforeApproval, setBeforeApproval] = useState<{
    readonly sequence: number;
    readonly liveProgress: number;
  }>();
  const advanced =
    !observing &&
    beforeApproval !== undefined &&
    ((Number.isSafeInteger(turn) && turn > beforeApproval.sequence) ||
      conversation.messages.some(
        (message) =>
          message.role === 'assistant' &&
          ((!message.liveOnly && (message.sequence ?? 0) > beforeApproval.sequence) ||
            (message.liveProgress?.received ?? 0) > beforeApproval.liveProgress),
      ));

  if (
    observing &&
    !historyLoading &&
    (beforeApproval?.sequence !== sequence || beforeApproval.liveProgress !== liveProgress)
  ) {
    setBeforeApproval({ sequence, liveProgress });
  } else if (!observing && beforeApproval && (receiptDisplayed || advanced)) {
    setBeforeApproval(undefined);
  }
  if (status !== 'succeeded' || historyLoading || !beforeApproval || receiptDisplayed || advanced)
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
