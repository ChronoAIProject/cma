import type { ReactNode } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { PressButton } from '../ui/Button';
import { THINKING_NO_PROGRESS_THRESHOLD_MS, type recordedTurnActivity } from './ThinkingProgress';
import type { TurnStatus } from './turnPresentation';
import { stopNeedsAttention, stopStatusText, type StopDisplay } from './transport/stopPresentation';
import styles from './Thinking.module.css';

export function ActivityTrigger({
  id,
  open,
  onOpen,
  onFocus,
  onBlur,
}: {
  readonly id?: string;
  readonly open: boolean;
  readonly onOpen: () => void;
  readonly onFocus?: () => void;
  readonly onBlur?: () => void;
}) {
  return (
    <PressButton
      id={id}
      size="sm"
      placement={styles.togglePlacement}
      aria-haspopup="dialog"
      aria-expanded={open}
      onPress={onOpen}
      onFocus={onFocus}
      onBlur={onBlur}
    >
      View activity
    </PressButton>
  );
}

export function Thinking({
  status = 'activity',
  observationAge,
  recordedActivity,
  stopPresentation,
  children,
}: {
  readonly status?: TurnStatus;
  readonly observationAge: number;
  readonly recordedActivity?: ReturnType<typeof recordedTurnActivity>;
  readonly stopPresentation?: StopDisplay;
  readonly children?: ReactNode;
}) {
  const stalled = status === 'activity' && observationAge >= THINKING_NO_PROGRESS_THRESHOLD_MS;
  const phase = recordedActivity?.phase === 'Reasoning' ? 'Thinking' : recordedActivity?.phase;
  const label =
    status === 'stopping'
      ? 'Stopping…'
      : status === 'unconfirmed'
        ? 'Activity status is unconfirmed'
        : stalled
          ? 'No new activity seen here'
          : phase === undefined || phase === 'Waiting for a response'
            ? 'Working'
            : phase;
  const admittedStop =
    stopPresentation && 'onCheckStatus' in stopPresentation ? stopPresentation : undefined;
  const stopMessage = stopStatusText(stopPresentation, status === 'stopping');
  const needsAttention = stopNeedsAttention(stopPresentation);
  const checkStatus = admittedStop?.phase !== 'waiting' ? admittedStop?.onCheckStatus : undefined;

  return (
    <section className="thinking" aria-label="What the agent is working through">
      <div
        className={`thinking__key ${styles.key}`}
        data-stop-feedback={needsAttention || undefined}
      >
        {children}
        {checkStatus ? (
          <PressButton size="sm" placement={styles.togglePlacement} onPress={checkStatus}>
            Check status
          </PressButton>
        ) : null}
        {needsAttention ? null : <span aria-hidden="true">·</span>}
        <span className={styles.phase}>
          <AsyncStatus as="span" live="polite">
            {stopMessage ?? label}
          </AsyncStatus>
          {stalled && stopMessage === undefined ? (
            <span aria-live="off"> for {Math.floor(observationAge / 60_000)}m</span>
          ) : null}
        </span>
      </div>
    </section>
  );
}
