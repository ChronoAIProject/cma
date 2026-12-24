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

/** What this tab has saved about stopping this response. */
export function savedStop(
  records: SavedCommands | undefined,
  target: StopTarget | undefined,
): SavedStop | undefined {
  if (!records || !target) return undefined;
  const concerns = (responseId: string, turn: number) =>
    String(turn) === target.turn &&
    (target.responseId === undefined || target.responseId === responseId);
  try {
    const control = records.readControl();
    if (
      control?.body.command.type === 'cancel' &&
      concerns(control.responseId, control.body.turn_sequence)
    ) {
      if (control.commandId !== null) return { state: 'accepted', commandId: control.commandId };
      const phase = records.readStopRecovery(control)?.phase;
      return phase === 'sending' || phase === 'accepted'
        ? { state: 'unanswered' }
        : { state: 'repeatable', retryAt: records.stopRepeatableAt(control) };
    }
    const pair = records.interruption.read();
    if (!pair || !concerns(pair.responseId, pair.body.turn_sequence)) return undefined;
    return pair.receipt
      ? { state: 'accepted', commandId: pair.receipt.controlId, withMessage: true }
      : { state: 'repeatable', withMessage: true };
  } catch {
    // The account changed or the record cannot be read. The command itself reports that.
    return undefined;
  }
}
