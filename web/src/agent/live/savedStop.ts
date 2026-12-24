import type { SavedCommands } from '../transport/journal';
import type { ConversationState } from '../model';
import type { SavedStop, StopTarget } from './stop';

/** The running response, named the way Stop events name it. */
export function stopTarget({
  activeRunId,
  responseBinding,
}: ConversationState): StopTarget | undefined {
  return activeRunId === undefined
    ? undefined
    : { turn: activeRunId, responseId: responseBinding?.responseId };
}

/** Every request to stop this response that the tab has saved. `currentStop` chooses. */
export function savedStops(
  records: SavedCommands | undefined,
  target: StopTarget | undefined,
): readonly SavedStop[] {
  if (!records || !target) return [];
  const concerns = (responseId: string, turn: number) =>
    String(turn) === target.turn &&
    (target.responseId === undefined || target.responseId === responseId);
  const saved: SavedStop[] = [];
  try {
    const pair = records.interruption.read();
    if (pair && concerns(pair.responseId, pair.body.turn_sequence)) {
      const known = { withMessage: true, revision: pair.body.expected_agent_revision };
      saved.push(
        pair.receipt
          ? { ...known, state: 'accepted', commandId: pair.receipt.controlId }
          : { ...known, state: 'repeatable' },
      );
    }
    const control = records.readControl();
    if (
      control?.body.command.type === 'cancel' &&
      concerns(control.responseId, control.body.turn_sequence)
    ) {
      const { commandId } = control;
      const revision = control.body.expected_agent_revision;
      const phase = commandId === null ? records.readStopRecovery(control)?.phase : undefined;
      if (commandId !== null) saved.push({ revision, state: 'accepted', commandId });
      else if (phase === 'sending' || phase === 'accepted')
        saved.push({ revision, state: 'unanswered' });
      else
        saved.push({ revision, state: 'repeatable', retryAt: records.stopRepeatableAt(control) });
    }
    return saved;
  } catch {
    // The account changed or a record cannot be read. The command itself reports that.
    return [];
  }
}
