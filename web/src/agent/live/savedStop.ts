import type { ConversationState } from '../model';
import type { ControlRecord } from '../transport/controlRecord';
import type { SavedCommands } from '../transport/journal';
import { currentStop, type SavedStop, type StopTarget } from './stop';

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

/** An action that the server has accepted and whose result this tab still has to learn. */
export interface AcceptedAction {
  readonly commandId: string;
  readonly key: string;
  readonly responseId: string;
  readonly turnSequence: number;
  /** Whether it stops the response. */
  readonly cancel: boolean;
  /** Whether a new message was sent with that Stop. */
  readonly withMessage: boolean;
}

/** The accepted action of the latest turn. Of two that stop that turn, the current Stop. */
export function acceptedAction(
  records: SavedCommands,
  undelivered: readonly string[],
): AcceptedAction | undefined {
  try {
    const control = records.readControl();
    const pair = records.interruption.read();
    const turn = Math.max(
      control?.commandId ? control.body.turn_sequence : 0,
      pair?.receipt ? pair.body.turn_sequence : 0,
    );
    const accepted = savedStops(records, { turn: String(turn) }).filter(
      ({ state }) => state === 'accepted',
    );
    if (pair?.receipt && currentStop(accepted, undelivered)?.withMessage)
      return {
        commandId: pair.receipt.controlId,
        key: pair.key,
        responseId: pair.responseId,
        turnSequence: pair.body.turn_sequence,
        cancel: true,
        withMessage: true,
      };
    if (!control?.commandId) return;
    return {
      commandId: control.commandId,
      key: control.key,
      responseId: control.responseId,
      turnSequence: control.body.turn_sequence,
      cancel: control.body.command.type === 'cancel',
      withMessage: false,
    };
  } catch {
    // The account changed. Whoever asks the server learns that.
    return;
  }
}

/** The saved Stop that the server may have accepted without this tab learning it. */
export function unansweredStop(records: SavedCommands): ControlRecord | undefined {
  try {
    const control = records.readControl();
    return control?.commandId === null && control.body.command.type === 'cancel'
      ? control
      : undefined;
  } catch {
    return;
  }
}
