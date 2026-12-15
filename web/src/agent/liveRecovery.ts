import type { ConversationState, RecoveryNotice } from './model';

export const waitingForRecordedOutput = 'Live reply may be incomplete. Waiting for recorded output.';

/** A terminal ends live recovery, but cannot make an unrecorded fragment complete. */
export function settleLiveRecovery(state: ConversationState): ConversationState {
  const closed = state.agentStatus === 'stopped' || state.agentStatus === 'deleted';
  const ended = (runId: string | undefined) =>
    closed || (runId !== undefined && state.turnOutcomes?.[runId] !== undefined);
  const partialRuns = new Map<string, boolean>();
  for (const { runId, liveOnly, livePrefixUnverified } of state.messages) {
    if (runId === undefined || !liveOnly || !ended(runId)) continue;
    partialRuns.set(runId, !livePrefixUnverified || partialRuns.get(runId) === true);
  }
  const recovery: RecoveryNotice[] = state.recovery.filter((notice) => {
    if (notice.id.startsWith('partial-output:')) return partialRuns.has(notice.runId ?? '');
    return (
      notice.clearsOn === undefined ||
      !(
        ended(notice.runId) ||
        (notice.runId === undefined && state.activeRunId === undefined && ended(state.latestTurnId))
      )
    );
  });
  for (const [runId, hasVisiblePartial] of partialRuns) {
    const id = `partial-output:${runId}`;
    if (recovery.some((notice) => notice.id === id)) continue;
    recovery.push({
      id,
      runId,
      afterSequence: state.cursor,
      title: 'Incomplete live output',
      detail: hasVisiblePartial
        ? 'This turn ended before all visible reply text was recorded. The partial text is retained here and may be incomplete.'
        : 'This turn ended before the full reply was recorded.',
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
