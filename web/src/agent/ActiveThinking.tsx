import { useMemo, useRef, useState, type ReactNode } from 'react';
import type { ConversationState } from './model';
import { ActivityTrigger, Thinking } from './Thinking';
import { ActivityDialog } from './ActivityDialog';
import { Presence } from '../ui/Presence';
import timeline from './TurnLayout.module.css';
import { thinkingProgressKey, recordedTurnActivity, useTurnClock } from './ThinkingProgress';
import { turnShowsStop, turnStatus, type TurnStatus } from './turnPresentation';
import type { StopDisplay } from './transport/stopPresentation';

export function ActiveThinking({
  conversation,
  status = turnStatus(conversation),
  stopPresentation,
  stopReviewId,
  activityTrigger,
}: {
  readonly conversation: ConversationState;
  readonly status?: TurnStatus;
  readonly stopPresentation?: StopDisplay;
  readonly stopReviewId?: string;
  readonly activityTrigger?: ReactNode;
}) {
  const runId = conversation.activeRunId;
  const progressKey = useMemo(
    () =>
      runId === undefined
        ? undefined
        : JSON.stringify([conversation.agentIncarnation, runId, thinkingProgressKey(conversation)]),
    [conversation, runId],
  );
  const clock = useTurnClock(progressKey);
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLDivElement>(null);
  const last = conversation.latestTurnId;
  const outcome = last === undefined ? undefined : conversation.turnOutcomes?.[last];
  if (
    runId === undefined &&
    (outcome === 'interrupted' ||
      (outcome !== undefined && !conversation.toolCalls.some((tool) => tool.runId === last)))
  )
    return null;

  const activity =
    runId !== undefined && status !== 'covered' ? recordedTurnActivity(conversation) : undefined;
  const stop = turnShowsStop(status, stopPresentation) ? stopPresentation : undefined;
  return (
    <>
      <Presence>
        {activity === undefined ? null : (
          <div className={`active-thinking ${timeline.activity}`} ref={trigger}>
            <Thinking
              key={runId}
              status={status}
              stopPresentation={stop}
              stopReviewId={stopReviewId}
              observationAge={clock.observationAge}
              recordedActivity={activity}
            >
              {activityTrigger ?? <ActivityTrigger open={open} onOpen={() => setOpen(true)} />}
            </Thinking>
          </div>
        )}
      </Presence>
      {open && activity && !activityTrigger && (
        <ActivityDialog
          tools={conversation.toolCalls.filter((tool) => tool.runId === runId)}
          conversation={conversation}
          activeRunId={runId}
          now={clock.now}
          stopPresentation={stop}
          stopConfirmed={status === 'stopping'}
          onClose={() => setOpen(false)}
          getActivityTrigger={() => trigger.current?.querySelector('button') ?? null}
        />
      )}
    </>
  );
}
