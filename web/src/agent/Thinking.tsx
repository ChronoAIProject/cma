import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useId, useRef, useState } from 'react';
import { elapsedTime } from './workspaceTime';
import {
  THINKING_NO_PROGRESS_THRESHOLD_MS,
  WAITING_FOR_MORE_ACTIVITY,
  type recordedTurnActivity,
} from './ThinkingProgress';
import { relativeMessageTime } from './relativeTime';
import type { TurnStatus } from './turnPresentation';
import { stopView, type StopState } from './live';
import './Thinking.css';
import timeline from './TurnLayout.module.css';

export interface ThinkingActivityBody {
  readonly text: string;
  readonly truncated: boolean;
}

/** A currently pending tool call, removed from this disclosure when it settles. */
export interface ThinkingActivity {
  readonly id: string;
  readonly kind: string;
  readonly target: string;
  readonly status: string;
  readonly durationMs?: number | null;
  readonly arguments?: ThinkingActivityBody | null;
  readonly result?: ThinkingActivityBody | null;
  readonly detail?: ThinkingActivityBody;
}

interface ThinkingProps {
  readonly status?: TurnStatus;
  /** Present only while the reply explains the Stop. */
  readonly stop?: StopState;
  readonly onReload?: () => void;
  readonly now: number;
  readonly observationAge: number;
  readonly text?: string;
  readonly activities?: readonly ThinkingActivity[];
  readonly startedAt?: string;
  readonly recordedActivity?: ReturnType<typeof recordedTurnActivity>;
}

export function activityDuration(activity: ThinkingActivity): string {
  const duration = activity.durationMs;
  if (duration === undefined || duration === null) {
    return ['started', 'pending', 'running', 'in_progress'].includes(activity.status.toLowerCase())
      ? 'ongoing'
      : 'not reported';
  }
  if (duration < 1000) return `${String(duration)}ms`;
  const seconds = duration / 1000;
  return `${Number.isInteger(seconds) ? String(seconds) : seconds.toFixed(1)}s`;
}

export function activitySummary(activity: ThinkingActivity): string {
  return `${activity.kind} - ${activity.target} - ${activity.status} - ${activityDuration(activity)}`;
}

/** Active-turn liveness, with a clock anchored to the public turn record rather than mount. */
export function Thinking({
  status = 'activity',
  text = '',
  activities = [],
  startedAt,
  now,
  observationAge,
  recordedActivity,
  stop,
  onReload,
}: ThinkingProps) {
  const [open, setOpen] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const bodyId = useId();
  const start = Date.parse(startedAt ?? '');
  const seconds = Number.isFinite(start)
    ? Math.max(0, Math.floor((now - start) / 1000))
    : undefined;

  const stalled = status === 'activity' && observationAge >= THINKING_NO_PROGRESS_THRESHOLD_MS;
  const recordedPhase = recordedActivity?.phase;
  const phase = recordedPhase === 'Reasoning' ? 'Thinking' : recordedPhase;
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
  const showElapsed = status === 'activity' && !stalled && seconds !== undefined;
  const stopped = stop && stopView(stop, status === 'stopping');
  const checkStatus = stopped?.next?.action === 'reload' ? stopped.next : undefined;

  useEffect(() => {
    const body = bodyRef.current;
    if (body !== null && open) body.scrollTop = body.scrollHeight;
  }, [activities, text, open]);

  return (
    <section className={`thinking ${timeline.turn}`} aria-label="What the agent is working through">
      <div className="thinking__key">
        {checkStatus ? (
          <button
            type="button"
            className="thinking__activity-toggle"
            disabled={!onReload || checkStatus.working}
            onClick={onReload}
          >
            {checkStatus.working ? 'Checking…' : checkStatus.label}
          </button>
        ) : null}
        {showElapsed ? (
          <span className={`thinking__elapsed ${timeline.elapsed}`} aria-live="off">
            {elapsedTime(seconds * 1000)}
          </span>
        ) : null}
        {checkStatus || showElapsed ? <span aria-hidden="true">·</span> : null}
        <button
          type="button"
          className="thinking__activity-toggle"
          aria-expanded={open}
          aria-controls={open ? bodyId : undefined}
          onClick={() => setOpen((value) => !value)}
        >
          View activity
        </button>
        <span aria-hidden="true">·</span>
        <span className={timeline.phase}>
          <AsyncStatus as="span" live="polite">
            {stopped?.text ?? label}
          </AsyncStatus>
          {stalled ? (
            <span aria-live="off"> for {Math.floor(observationAge / 60_000)}m</span>
          ) : null}
        </span>
      </div>
      {open ? (
        <div id={bodyId} className={timeline.details}>
          {stop?.phase === 'stopping' && stop.delivery === 'delivered' ? (
            <p className="message__delivery">
              The Stop request was delivered; the reply has not ended yet.
            </p>
          ) : null}
          {recordedActivity === undefined ? null : (
            <dl className="thinking__facts">
              <dt>Current phase</dt>
              <dd>{phase}</dd>
              <dt>Phase started</dt>
              <dd>
                <ActivityTime value={recordedActivity.since} now={now} />
              </dd>
              <dt>Last recorded progress</dt>
              <dd>
                <ActivityTime value={recordedActivity.lastAt} now={now} />
              </dd>
            </dl>
          )}
          {text === '' && activities.length === 0 ? (
            phase !== WAITING_FOR_MORE_ACTIVITY && (
              <p className="message__delivery">No reasoning or tool details recorded yet.</p>
            )
          ) : (
            <div className="thinking__body" ref={bodyRef}>
              {text === '' ? null : <div className="thinking__reasoning">{text}</div>}
              {activities.length === 0 ? null : (
                <ul className="thinking__activities">
                  {activities.map((item) => (
                    <li className="thinking__activity" key={item.id}>
                      <p className="thinking__activityline">{activitySummary(item)}</p>
                      <ActivityBody label="Arguments" body={item.arguments} />
                      <ActivityBody label="Result" body={item.result} />
                      <ActivityBody label="Details" body={item.detail} />
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </div>
      ) : null}
    </section>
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

export function ActivityBody({
  label,
  body,
}: {
  readonly label: string;
  readonly body?: ThinkingActivityBody | null;
}) {
  if (body === undefined || body === null) return null;
  return (
    <details className="thinking__activitybody">
      <summary>{label}</summary>
      <pre>{body.text}</pre>
      {body.truncated ? <p>The recorded body was truncated.</p> : null}
    </details>
  );
}
