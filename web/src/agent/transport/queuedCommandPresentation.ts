import type { ConversationMessage, ConversationState } from '../model';
import { recordedQueueInputs } from '../queuePresentation';
import { queuedOutcomeText, type QueuedInputOutcome } from './queuedCommandOutcomes';
import { confirmedQueueEdits, type KnownCommand } from './queuedCommandText';
import { queueAttention, quietOutcome } from './queuedInputJournal';
import type { QueuedInputRow } from './queuedInputsStatus';

export function matchRecordedQueueInput(
  messages: readonly ConversationMessage[],
  binding: ConversationState['responseBinding'],
) {
  const matchInput = recordedQueueInputs(messages, binding);
  return (commandId: string, responseId?: string) => {
    const match = matchInput(commandId, responseId);
    if (!match || responseId !== undefined) return match;
    const ambiguous = messages.some(
      (message) =>
        message !== match.message &&
        message.commandId === commandId &&
        message.role === 'user' &&
        message.status === 'complete' &&
        !message.liveOnly,
    );
    return ambiguous ? undefined : match;
  };
}

export function queueSnapshot(
  known: ReadonlyMap<string, KnownCommand>,
  error?: string,
  savedRows: readonly QueuedInputRow[] = [],
) {
  const items: QueuedInputRow[] = [];
  const outcomes: QueuedInputOutcome[] = [];
  let unresolvedIdentity = false;
  for (const entry of known.values()) {
    if (entry.delivered && entry.outcome.kind === 'unknown') continue;
    const readFailed =
      entry.failures > 0 &&
      !entry.delivered &&
      !entry.outcome.terminal &&
      !queueAttention(entry.outcome.kind);
    if (entry.present && entry.row && !entry.outcome.terminal) items.push(entry.row);
    else if (entry.responseId)
      outcomes.push({
        commandId: entry.commandId,
        responseId: entry.responseId,
        input: entry.input,
        ...(entry.revisionPending && !entry.delivered && { revisionPending: true }),
        ...(entry.delivered && { executionObserved: true }),
        ...entry.outcome,
        ...(readFailed && { kind: 'unknown', readFailed: true }),
      });
    else if (!entry.delivered && !quietOutcome(entry.outcome)) unresolvedIdentity = true;
  }
  return {
    items: [
      ...items,
      ...savedRows.filter(({ commandId }) => {
        const entry = known.get(commandId);
        return (
          !entry ||
          (!entry.present &&
            !entry.delivered &&
            entry.failures === 0 &&
            (entry.outcome.kind === 'waiting' || entry.outcome.kind === 'unknown'))
        );
      }),
    ],
    outcomes,
    confirmedEdits: confirmedQueueEdits(known.values()),
    managedCommandIds: new Set(known.keys()),
    error: error ?? (unresolvedIdentity ? queuedOutcomeText.unknown : undefined),
  };
}
