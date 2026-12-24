import type { ConversationState } from '../model';
import type { ControlRecord } from '../transport/controlRecord';
import type { SavedCommands } from '../transport/journal';
import type { InputMessage } from './input';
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

/** A message that the server has accepted together with the Stop of a response. */
interface Interruption {
  readonly key: string;
  readonly controlId: string;
  readonly responseId: string;
  readonly turn: number;
  readonly revision: number;
}

/** A message that is not accepted stops nothing. It says itself what became of it. */
const interruptions = (messages: readonly InputMessage[]): readonly Interruption[] =>
  messages.flatMap(({ id: key, request, delivery }) => {
    if (request?.kind !== 'interrupt' || delivery.phase !== 'accepted') return [];
    const { responseId, turn, revision } = request;
    const { controlId } = delivery;
    return controlId === undefined ? [] : [{ key, controlId, responseId, turn, revision }];
  });

/** Every request to stop this response that the tab has saved. `currentStop` chooses. */
export function savedStops(
  records: SavedCommands | undefined,
  target: StopTarget | undefined,
  messages: readonly InputMessage[] = [],
): readonly SavedStop[] {
  if (!records || !target) return [];
  const concerns = (responseId: string, turn: number) =>
    String(turn) === target.turn &&
    (target.responseId === undefined || target.responseId === responseId);
  const saved: SavedStop[] = interruptions(messages)
    .filter(({ responseId, turn }) => concerns(responseId, turn))
    .map(({ controlId: commandId, revision }) => {
      return { withMessage: true, revision, state: 'accepted', commandId };
    });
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
  messages: readonly InputMessage[] = [],
): AcceptedAction | undefined {
  try {
    const control = records.readControl();
    const earlier = records.interruption.read();
    const pairs = [
      ...interruptions(messages),
      ...(earlier?.receipt
        ? [
            {
              key: earlier.key,
              controlId: earlier.receipt.controlId,
              responseId: earlier.responseId,
              turn: earlier.body.turn_sequence,
              revision: earlier.body.expected_agent_revision,
            },
          ]
        : []),
    ];
    const turn = Math.max(
      control?.commandId ? control.body.turn_sequence : 0,
      ...pairs.map((pair) => pair.turn),
    );
    const accepted = savedStops(records, { turn: String(turn) }, messages).filter(
      ({ state }) => state === 'accepted',
    );
    const current = currentStop(accepted, undelivered);
    const pair =
      current?.state === 'accepted'
        ? pairs.find(({ controlId }) => controlId === current.commandId)
        : undefined;
    if (pair)
      return {
        commandId: pair.controlId,
        key: pair.key,
        responseId: pair.responseId,
        turnSequence: pair.turn,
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
