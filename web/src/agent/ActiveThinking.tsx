import { elapsedTime, toolDuration } from './workspaceTime';
import type { ConversationState } from './model';
import { Thinking } from './Thinking';
import { isPendingTool } from './toolStatus';
import { Presence } from '../ui/Presence';
import { useThinkingPlacement } from './thinkingPlacement';
import { useMemo } from 'react';
import { thinkingProgressKey, recordedTurnActivity, useTurnClock } from './ThinkingProgress';
import { RESPONSE_STOP_COMMAND_NOTICE } from './stopAgentCopy';
import { turnStatus, type TurnStatus } from './turnPresentation';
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
  const placement = useThinkingPlacement(conversation);
  const progressKey = useMemo(
    () =>
      runId === undefined
        ? undefined
        : JSON.stringify([conversation.agentIncarnation, runId, thinkingProgressKey(conversation)]),
    [conversation, runId],
  );
  const clock = useTurnClock(progressKey);
  const last = conversation.latestTurnId;
  if (runId === undefined && last && conversation.turnOutcomes?.[last] === 'interrupted') {
    const timing = conversation.turnTiming?.[last];
    const duration = toolDuration(timing?.startedAt, timing?.finishedAt);
    return (
      <div className="workspace-stopped" role="status">
        <span aria-hidden="true">■</span>
        <span>
          {duration === undefined
            ? 'Response interrupted.'
            : `Response interrupted after ${elapsedTime(duration)}.`}{' '}
          {RESPONSE_STOP_COMMAND_NOTICE} Review the conversation before sending another message.
        </span>
      </div>
    );
  }

  const activity =
    runId !== undefined && status !== 'covered' ? recordedTurnActivity(conversation) : undefined;
  return (
    <Presence>
      {activity === undefined ? null : (
        <div className="active-thinking" ref={placement} aria-live="off">
          <div className="active-thinking__content">
            <Thinking
              key={runId}
              status={status}
              stopPresentation={
                status === 'stopping' ||
                (stopPresentation && !('onCheckStatus' in stopPresentation))
                  ? stopPresentation
                  : undefined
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
        </div>
      )}
    </Presence>
  );
}
