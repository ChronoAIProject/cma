import { AsyncStatus } from '../ui/AsyncStatus';
import { usePresenceExiting } from '../ui/Presence';
import { useEffect, useId, useRef, useState } from 'react';
import { elapsedTime, toolDuration } from './workspaceTime';
import { THINKING_NO_PROGRESS_THRESHOLD_MS, type recordedTurnActivity } from './ThinkingProgress';
import { relativeMessageTime } from './relativeTime';
import { StopHintTarget } from './ResponseStop';
import type { TurnStatus } from './turnPresentation';
import { stopStatusText, type StopDisplay } from './transport/stopPresentation';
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
  readonly stopPresentation?: StopDisplay;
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
  stopPresentation,
}: ThinkingProps) {
  const [open, setOpen] = useState(false);
  const exiting = usePresenceExiting();
  const bodyRef = useRef<HTMLDivElement>(null);
  const bodyId = useId();
  const stalled = status === 'activity' && observationAge >= THINKING_NO_PROGRESS_THRESHOLD_MS;
  const recordedPhase = recordedActivity?.phase;
  const phase = recordedPhase === 'Reasoning' ? 'Thinking' : recordedPhase;
  const toolPhase = recordedActivity?.phase === 'Running a tool';
  const starts = toolPhase ? recordedActivity.starts : undefined;
  const sampledAt = starts && new Date(now).toISOString();
  const toolStartedAt =
    starts && toolDuration(starts.newest, sampledAt) ? starts.oldest : undefined;
  const toolAge = toolStartedAt === undefined ? undefined : toolDuration(toolStartedAt, sampledAt);
  const turnStart = Date.parse(startedAt ?? '');
  const turnSeconds = Number.isFinite(turnStart) ? Math.max(0, Math.floor((now - turnStart) / 1000)) : undefined;
  const toolSeconds = toolAge && Number(toolAge.ticks / toolAge.ticksPerSecond);
  const seconds = toolPhase ? toolSeconds : turnSeconds;
  const phaseLabel =
    toolPhase && activities.length > 1 ? `Running ${activities.length} tools` : phase;
  const label =
    status === 'stopping'
      ? 'Stopping…'
      : status === 'unconfirmed'
        ? 'Activity status is unconfirmed'
        : stalled
          ? 'No new activity seen here'
          : phase === undefined || phase === 'Waiting for a response'
            ? 'Working'
            : phaseLabel;
  const showElapsed = status === 'activity' && !stalled && seconds !== undefined;
  const admittedStop =
    stopPresentation && 'onCheckStatus' in stopPresentation ? stopPresentation : undefined;

  useEffect(() => {
    const body = bodyRef.current;
    if (body !== null && open) body.scrollTop = body.scrollHeight;
  }, [activities, text, open]);

  return (
    <section className={`thinking ${timeline.turn}`} aria-label="What the agent is working through">
      <div className="thinking__key">
        <span className={timeline.phase}>
          <AsyncStatus as="span" live="polite">
            {stopStatusText(stopPresentation, status === 'stopping') ?? label}
            {toolPhase &&
            activities.length > 0 &&
            status === 'activity' &&
            !stalled &&
            !exiting &&
            !stopPresentation ? (
              <StopHintTarget />
            ) : null}
          </AsyncStatus>
          {stalled ? (
            <span aria-live="off"> for {Math.floor(observationAge / 60_000)}m</span>
          ) : null}
        </span>
        {admittedStop && admittedStop.phase !== 'waiting' ? (
          <button
            type="button"
            className="thinking__activity-toggle"
            onClick={admittedStop.onCheckStatus}
          >
            Check status
          </button>
        ) : null}
        {showElapsed ? (
          <>
            <span aria-hidden="true">·</span>
            <span className={`thinking__elapsed ${timeline.elapsed}`} aria-live="off">
              {elapsedTime(seconds * 1000)}
            </span>
          </>
        ) : null}
        <span aria-hidden="true">·</span>
        <button
          type="button"
          className="thinking__activity-toggle"
          aria-expanded={open}
          aria-controls={open ? bodyId : undefined}
          onClick={() => setOpen((value) => !value)}
        >
          View activity
        </button>
      </div>
      {open ? (
        <div id={bodyId} className={timeline.details}>
          {admittedStop?.delivered ? (
            <p className="message__delivery">
              The Stop request was delivered; the reply has not ended yet.
            </p>
          ) : null}
          {recordedActivity === undefined ? null : (
            <dl className="thinking__facts">
              <dt>Current phase</dt>
              <dd>{phaseLabel}</dd>
              <dt>{toolPhase ? 'Oldest active tool' : 'Phase started'}</dt>
              <dd>
                <ActivityTime
                  value={toolPhase ? toolStartedAt : recordedActivity.since}
                  now={now}
                />
              </dd>
              <dt>Last recorded progress</dt>
              <dd>
                <ActivityTime value={recordedActivity.lastAt} now={now} />
              </dd>
            </dl>
          )}
          {text === '' && activities.length === 0 ? (
            phase !== 'Waiting for more activity' && (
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
