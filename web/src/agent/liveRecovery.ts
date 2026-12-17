import type { ConversationState, RecoveryNotice } from './model';

export const waitingForRecordedOutput =
  'Live reply may be incomplete. Waiting for recorded output.';
export const replyIncomplete = 'Reply incomplete';

export function isIncompleteReplyNotice(notice: RecoveryNotice): boolean {
  return notice.id.startsWith('partial-output:');
}

/** A terminal ends live recovery, but cannot make an unrecorded fragment complete. */
export function settleLiveRecovery(state: ConversationState): ConversationState {
  const closed = state.agentStatus === 'stopped' || state.agentStatus === 'deleted';
  const ended = (runId: string | undefined) =>
    closed || (runId !== undefined && state.turnOutcomes?.[runId] !== undefined);
  const partialRuns = new Map<string, number>();
  for (const { runId, liveOnly, order } of state.messages) {
    if (runId === undefined || !liveOnly || !ended(runId)) continue;
    partialRuns.set(runId, Math.max(partialRuns.get(runId) ?? 0, order ?? 0));
  }
  const recovery: RecoveryNotice[] = state.recovery
    .filter((notice) => {
      if (notice.discardedReply) return true;
      if (isIncompleteReplyNotice(notice)) return partialRuns.has(notice.runId ?? '');
      return (
        notice.clearsOn === undefined ||
        !(
          ended(notice.runId) ||
          (notice.runId === undefined &&
            state.activeRunId === undefined &&
            ended(state.latestTurnId))
        )
      );
    })
    .map((notice) =>
      notice.discardedReply && notice.clearsOn !== undefined && ended(notice.runId)
        ? { ...notice, clearsOn: undefined, title: replyIncomplete }
        : notice,
    );
  for (const [runId, replyOrder] of partialRuns) {
    const id = `partial-output:${runId}`;
    if (recovery.some((notice) => notice.id === id)) continue;
    recovery.push({
      id,
      runId,
      afterSequence: state.cursor,
      order: replyOrder,
      title: replyIncomplete,
      detail: '',
    });
  }
  return {
    ...state,
    recovery,
    messages: state.messages.map((message) =>
      message.liveOnly && ended(message.runId) && message.status === 'streaming'
        ? { ...message, status: 'error' }
        : message,
    ),
  };
}
