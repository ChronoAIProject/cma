import { useMemo } from 'react';
import {
  useRetainedOutputRead,
  type RetainedOutputAccess,
} from '../data/agentAuxiliary/retainedOutput';
import type { ConversationState, ConversationMessage } from './model';

export type { RetainedOutputAccess } from '../data/agentAuxiliary/retainedOutput';

/** Retrieve only a history-proven private prefix, under the current viewer's authority. */
export function useRetainedOutput(
  access: RetainedOutputAccess | undefined,
  conversation: ConversationState,
) {
  const turn = conversation.recovery.find(
    (notice) =>
      notice.retainedOutput?.available === true &&
      notice.runId !== undefined &&
      Number.isSafeInteger(Number(notice.runId)) &&
      Number(notice.runId) > 0 &&
      conversation.turnOutcomes?.[notice.runId] === 'failed',
  )?.runId;
  const { value, retry } = useRetainedOutputRead(access, turn);
  const message = useMemo<ConversationMessage | undefined>(
    () =>
      value?.output
        ? {
            id: value.output.id,
            runId: String(value.output.turn_sequence),
            role: 'assistant',
            content: value.content,
            status: 'error',
            at: value.output.failed_at,
            order: value.output.failure_sequence,
            finalAnswer: false,
            retainedPartial: { loading: value.loading, error: value.error, retry },
          }
        : undefined,
    [value, retry],
  );
  const display = useMemo(() => {
    if (!message) return conversation;
    const messages = conversation.messages.filter(
      (item) =>
        !(
          item.liveOnly &&
          item.role === 'assistant' &&
          item.runId === message.runId &&
          !value?.loading &&
          !value?.error &&
          message.content.startsWith(item.content)
        ),
    );
    return { ...conversation, messages: [...messages, message] };
  }, [conversation, message, value]);
  return { conversation: display, error: !message && turn ? value?.error : undefined, retry };
}
