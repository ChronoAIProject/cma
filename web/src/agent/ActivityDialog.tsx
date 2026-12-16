import { useCallback, useContext, useEffect, useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { Modal } from '../ui/Modal';
import { ComputerContext } from './environment/context';
import type { ConversationState, ToolCall } from './model';
import { elapsedTime } from './workspaceTime';
import { relativeMessageTime } from './relativeTime';
import { recordedTurnActivity, WAITING_FOR_MORE_ACTIVITY } from './ThinkingProgress';
import { ActivityToolRows } from './ToolCallRows';
import { stopNeedsAttention, stopStatusText, type StopDisplay } from './transport/stopPresentation';
import styles from './Thinking.module.css';

export function ActivityDialog({
  tools,
  conversation,
  activeRunId,
  onClose,
  getReturnFocus,
  now: externalTime,
  showElapsed = false,
  stopPresentation,
  stopConfirmed,
  review,
}: {
  readonly tools: readonly ToolCall[];
  readonly conversation: ConversationState;
  readonly activeRunId?: string;
  readonly onClose: () => void;
  readonly getReturnFocus?: () => HTMLElement | null;
  readonly now?: number;
  readonly showElapsed?: boolean;
  readonly stopPresentation?: StopDisplay;
  readonly stopConfirmed?: boolean;
  readonly review?: { readonly message: string; readonly onReview: () => void };
}) {
  const computer = useContext(ComputerContext);
  const [time, setTime] = useState(Date.now);
  const updatesElapsed = activeRunId !== undefined && externalTime === undefined;
  useEffect(() => {
    if (!updatesElapsed) return;
    const clock = window.setInterval(() => setTime(Date.now()), 1000);
    return () => window.clearInterval(clock);
  }, [updatesElapsed]);
  const now = externalTime ?? time;
  const activity =
    activeRunId === undefined || review ? undefined : recordedTurnActivity(conversation, now);
  const reasoning =
    activeRunId === undefined
      ? []
      : conversation.reasoning.filter((item) => item.runId === activeRunId && item.content);
  const start = activeRunId !== undefined ? Date.parse(conversation.activeRunStartedAt ?? '') : NaN;
  const stopDelivered =
    stopPresentation && 'delivered' in stopPresentation && stopPresentation.delivered;
  const stopMessage = stopNeedsAttention(stopPresentation)
    ? stopStatusText(stopPresentation, stopConfirmed ?? false)
    : undefined;
  const openOperations = useCallback(
    (id: string) => {
      const opener = getReturnFocus?.();
      onClose();
      computer?.selectTerminal(id, opener instanceof HTMLButtonElement ? opener : undefined);
    },
    [computer, getReturnFocus, onClose],
  );
  return (
    <Modal
      open
      headless
      title="Activity"
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      placement={styles.dialog}
      recoverFocusOnContentChange
    >
      <div className={styles.dialogHeader}>
        <h2>Activity</h2>
        <Button
          size="responsive"
          variant="ghost"
          aria-label="Close"
          icon={<IconCloseOutline16 />}
          onClick={onClose}
        />
      </div>
      <div className={styles.dialogNotice}>
        <AsyncStatus as="p" live="assertive">
          {review?.message}
          {stopMessage && <span>{stopMessage}</span>}
        </AsyncStatus>
        {review && (
          <Button size="sm" onClick={review.onReview}>
            Review
          </Button>
        )}
      </div>
      <div
        className={`modal__body ${styles.dialogBody}`}
        tabIndex={0}
        role="region"
        aria-label="Activity details"
      >
        <ActivityToolRows
          tools={tools}
          activeRunId={activeRunId}
          onOpenOperations={computer ? openOperations : undefined}
        />
        {stopDelivered && <p>The Stop request was delivered; the reply has not ended yet.</p>}
        {activity && (
          <dl className={styles.facts}>
            <dt>Current phase</dt>
            <dd>{activity.phase === 'Reasoning' ? 'Thinking' : activity.phase}</dd>
            {Number.isFinite(start) && (
              <>
                <dt className={showElapsed ? undefined : styles.compactElapsed}>Elapsed</dt>
                <dd className={showElapsed ? undefined : styles.compactElapsed} aria-live="off">
                  {elapsedTime(Math.max(0, now - start))}
                </dd>
              </>
            )}
            <dt>Phase started</dt>
            <dd>
              <ActivityTime value={activity.since} now={now} />
            </dd>
            <dt>Last recorded progress</dt>
            <dd>
              <ActivityTime value={activity.lastAt} now={now} />
            </dd>
          </dl>
        )}
        {reasoning.map((item) => (
          <p className={styles.reasoning} key={item.id}>
            {item.content}
          </p>
        ))}
        {!review &&
          reasoning.length === 0 &&
          tools.length === 0 &&
          activity?.phase !== WAITING_FOR_MORE_ACTIVITY && (
            <p>No reasoning or tool details recorded yet.</p>
          )}
      </div>
    </Modal>
  );
}

function ActivityTime({ value, now }: { readonly value?: string; readonly now: number }) {
  const label = relativeMessageTime(value, now);
  return label ? (
    <time aria-live="off" dateTime={value}>
      {label}
    </time>
  ) : (
    'Unavailable'
  );
}
