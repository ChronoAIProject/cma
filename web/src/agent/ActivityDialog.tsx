import {
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useState,
  useSyncExternalStore,
} from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { Modal } from '../ui/Modal';
import { ComputerContext } from './environment/context';
import type { ConversationState, ToolCall } from './model';
import { elapsedTime } from './workspaceTime';
import { relativeMessageTime } from './relativeTime';
import { recordedTurnActivity, THINKING_NO_PROGRESS_THRESHOLD_MS } from './ThinkingProgress';
import { ActivityToolRows } from './ToolCallRows';
import { stopNeedsAttention, stopStatusText, type StopDisplay } from './transport/stopPresentation';
import styles from './Thinking.module.css';

const stackNoticeQuery = '(width < 320px)';
const stackNoticeMatches = () => window.matchMedia(stackNoticeQuery).matches;
const subscribeStackNotice = (notify: () => void) => {
  const query = window.matchMedia(stackNoticeQuery);
  query.addEventListener('change', notify);
  return () => query.removeEventListener('change', notify);
};

export function ActivityDialog({
  tools,
  conversation,
  activeRunId,
  onClose,
  getActivityTrigger,
  getReturnFocus = getActivityTrigger,
  now: externalTime,
  getActivityHeader,
  stopPresentation,
  stopConfirmed,
  review,
}: {
  readonly tools: readonly ToolCall[];
  readonly conversation: ConversationState;
  readonly activeRunId?: string;
  readonly onClose: () => void;
  readonly getActivityTrigger: () => HTMLElement | null;
  readonly getReturnFocus?: () => HTMLElement | null;
  readonly now?: number;
  readonly getActivityHeader?: () => Element | null | undefined;
  readonly stopPresentation?: StopDisplay;
  readonly stopConfirmed?: boolean;
  readonly review?: {
    readonly key: string;
    readonly message: string;
    readonly onReview: () => void;
  };
}) {
  const computer = useContext(ComputerContext);
  const [time, setTime] = useState(Date.now);
  const stackNotice = useSyncExternalStore(subscribeStackNotice, stackNoticeMatches, () => false);
  const updatesElapsed = activeRunId !== undefined && externalTime === undefined;
  useEffect(() => {
    if (!updatesElapsed) return;
    const clock = window.setInterval(() => setTime(Date.now()), 1000);
    return () => window.clearInterval(clock);
  }, [updatesElapsed]);
  const now = externalTime ?? time;
  const activity = activeRunId === undefined ? undefined : recordedTurnActivity(conversation, now);
  const lastAt =
    activity?.phase === 'Responding' || activity?.phase === 'Reasoning'
      ? undefined
      : activity?.lastAt;
  const lastProgress =
    lastAt && now - Date.parse(lastAt) >= THINKING_NO_PROGRESS_THRESHOLD_MS
      ? relativeMessageTime(lastAt, now)
      : undefined;
  const reasoning =
    activeRunId === undefined
      ? []
      : conversation.reasoning.filter((item) => item.runId === activeRunId && item.content);
  const start = activeRunId !== undefined ? Date.parse(conversation.activeRunStartedAt ?? '') : NaN;
  const [headerClockStart, setHeaderClockStart] = useState<number>();
  useLayoutEffect(() => {
    const header = getActivityHeader?.();
    if (!header) return;
    const update = () => {
      const clock = header.querySelector<HTMLElement>('[data-turn-clock-start]');
      setHeaderClockStart(
        clock?.getClientRects().length ? Number(clock.dataset.turnClockStart) : undefined,
      );
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(header, { childList: true, subtree: true });
    window.addEventListener('resize', update);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', update);
    };
  }, [getActivityHeader]);
  const showElapsed = Number.isFinite(start) && start !== headerClockStart;
  const stopDelivered =
    stopPresentation && 'delivered' in stopPresentation && stopPresentation.delivered;
  const stopMessage = stopNeedsAttention(stopPresentation)
    ? stopStatusText(stopPresentation, stopConfirmed ?? false)
    : undefined;
  const hasDetails =
    tools.length > 0 || reasoning.length > 0 || showElapsed || !!lastProgress || !!stopDelivered;
  const noticeInHeader = !!(review || stopMessage) && hasDetails && !stackNotice;
  const noticeLabel =
    !review && !stopMessage && (!hasDetails || stackNotice)
      ? !hasDetails
        ? 'Waiting for activity'
        : activity?.phase === 'Reasoning'
          ? 'Thinking'
          : (activity?.phase ?? 'Recorded activity')
      : undefined;
  const openOperations = useCallback(
    (id: string) => {
      const opener = getActivityTrigger();
      onClose();
      computer?.selectTerminal(id, opener instanceof HTMLButtonElement ? opener : undefined);
    },
    [computer, getActivityTrigger, onClose],
  );
  return (
    <Modal
      open
      headless
      title="Activity"
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      placement={!hasDetails ? `${styles.dialog} ${styles.compactDialog}` : styles.dialog}
      recoverFocusOnContentChange
    >
      <header
        className={styles.dialogHeader}
        data-notice-in-header={noticeInHeader || undefined}
        data-stack-notice={stackNotice || undefined}
      >
        <h2>Activity</h2>
        <Button
          size="responsive"
          variant="ghost"
          placement={styles.dialogClosePlacement}
          aria-label="Close"
          icon={<IconCloseOutline16 />}
          onClick={onClose}
        />
        <div
          className={styles.dialogNotice}
          data-visible={!!(review || stopMessage || noticeLabel) || undefined}
          data-compact={!hasDetails || undefined}
        >
          <AsyncStatus as="p" live="assertive" aria-atomic="true">
            {review && <span key={review.key}>{review.message}</span>}
            {!review && stopMessage && <span>{stopMessage}</span>}
          </AsyncStatus>
          {noticeLabel && <p className={styles.waiting}>{noticeLabel}</p>}
          {review && (
            <Button
              size="responsive"
              variant="outline"
              placement={styles.reviewPlacement}
              onClick={review.onReview}
            >
              Review
            </Button>
          )}
        </div>
      </header>
      <div
        className={`modal__body ${styles.dialogBody}`}
        data-empty={!hasDetails || undefined}
        tabIndex={hasDetails ? 0 : undefined}
        role="region"
        aria-label="Activity details"
      >
        <ActivityToolRows
          tools={tools}
          activeRunId={activeRunId}
          onOpenOperations={computer ? openOperations : undefined}
        />
        {stopDelivered && <p>The Stop request was delivered; the reply has not ended yet.</p>}
        {(showElapsed || lastProgress) && (
          <dl className={styles.facts}>
            {showElapsed && (
              <>
                <dt>Elapsed</dt>
                <dd aria-live="off">{elapsedTime(Math.max(0, now - start))}</dd>
              </>
            )}
            {lastProgress && (
              <>
                <dt>Last progress</dt>
                <dd>
                  <time aria-live="off" dateTime={lastAt}>
                    {lastProgress}
                  </time>
                </dd>
              </>
            )}
          </dl>
        )}
        {reasoning.map((item) => (
          <p className={styles.reasoning} key={item.id}>
            {item.content}
          </p>
        ))}
        {review && stopMessage && (
          <AsyncStatus as="p" live="assertive">
            {stopMessage}
          </AsyncStatus>
        )}
      </div>
    </Modal>
  );
}
