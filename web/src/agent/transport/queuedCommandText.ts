import type { QueuedInputOutcome } from './queuedCommandOutcomes';
import { queueAttention, type ConfirmedQueuedEdit } from './queuedInputJournal';
import type { QueuedInputRow } from './queuedInputsStatus';

export interface KnownCommand {
  commandId: string;
  responseId?: string;
  input?: string;
  inputRevision?: number;
  revisionPending?: boolean;
  row?: QueuedInputRow;
  present: boolean;
  outcome: Pick<QueuedInputOutcome, 'kind' | 'terminal'>;
  revision: number;
  mutating: boolean;
  due: number;
  failures: number;
  delivered?: true;
  reading?: boolean;
  checkReview?: boolean;
  retryingRemoval?: boolean;
}

function currentQueueRow(entry: KnownCommand, row: QueuedInputRow | undefined) {
  if (
    row &&
    entry.inputRevision !== undefined &&
    (row.revision < entry.inputRevision ||
      (row.revision === entry.inputRevision && row.input !== entry.input))
  )
    return undefined;
  return row;
}

export function mergeQueueRow(entry: KnownCommand, row: QueuedInputRow | undefined) {
  const current = currentQueueRow(entry, row);
  if (row) entry.revisionPending = current === undefined;
  entry.row =
    entry.delivered || entry.outcome.terminal || queueAttention(entry.outcome.kind)
      ? undefined
      : current;
  entry.present = entry.row !== undefined;
  if (entry.row) {
    entry.input = entry.row.input;
    entry.inputRevision = entry.row.revision;
  }
}

export function applyConfirmedQueueEdits(
  known: ReadonlyMap<string, KnownCommand>,
  edits: Iterable<ConfirmedQueuedEdit>,
) {
  for (const edit of edits) {
    const entry = known.get(edit.commandId);
    if (!entry || (entry.responseId !== undefined && entry.responseId !== edit.responseId))
      continue;
    if (entry.inputRevision !== undefined && edit.revision <= entry.inputRevision) continue;
    entry.responseId ??= edit.responseId;
    entry.input = edit.text;
    entry.inputRevision = edit.revision;
    entry.row = currentQueueRow(entry, entry.row);
    if (!entry.row) entry.present = false;
  }
}

export function confirmedQueueEdits(entries: Iterable<KnownCommand>) {
  const edits = new Map<string, ConfirmedQueuedEdit>();
  for (const { commandId, responseId, inputRevision, input } of entries) {
    if (responseId !== undefined && inputRevision !== undefined && input !== undefined)
      edits.set(commandId, { commandId, responseId, revision: inputRevision, text: input });
  }
  return edits;
}
