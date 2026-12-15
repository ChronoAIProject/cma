import type { ConversationState } from './model';
import { Thinking } from './Thinking';
import { isPendingTool } from './toolStatus';
import { Presence } from '../ui/Presence';
import timeline from './TurnLayout.module.css';
import { useMemo } from 'react';
import { thinkingProgressKey, recordedTurnActivity, useTurnClock } from './ThinkingProgress';
import { turnShowsStop, turnStatus, type TurnStatus } from './turnPresentation';
import type { StopDisplay } from './transport/stopPresentation';

export function ActiveThinking({
  conversation,
  status = turnStatus(conversation),
  stopPresentation,
}: {
  readonly conversation: ConversationState;
  readonly status?: TurnStatus;
  readonly stopPresentation?: StopDisplay;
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
  const last = conversation.latestTurnId;
  if (runId === undefined && last && conversation.turnOutcomes?.[last] === 'interrupted')
    return null;

  const activity =
    runId !== undefined && status !== 'covered'
      ? recordedTurnActivity(conversation, clock.now)
      : undefined;
  return (
    <Presence>
      {activity === undefined ? null : (
        <div className={`active-thinking ${timeline.activity}`}>
          <Thinking
            key={runId}
            status={status}
            stopPresentation={
              turnShowsStop(status, stopPresentation) ? stopPresentation : undefined
            }
            {...clock}
            startedAt={conversation.activeRunStartedAt}
            recordedActivity={activity}
            text={conversation.reasoning
              .filter((item) => item.runId === runId)
              .map((item) => item.content)
              .join('\n')}
            activities={conversation.toolCalls
              .filter((item) => item.runId === runId && isPendingTool(item))
              .map((item) => ({
                id: item.id,
                kind: item.kind ?? 'Tool',
                target: item.title,
                status: item.status,
                detail:
                  item.detail === undefined ? undefined : { text: item.detail, truncated: false },
              }))}
          />
        </div>
      )}
    </Presence>
  );
}
