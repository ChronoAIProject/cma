import { InterruptionJournal } from '../transport/interruptionJournal';
import { parseRecord } from '../transport/journalRecord';
import { LegacySuggestionJournal } from '../transport/legacySuggestionJournal';
import { QueuedInputJournal, type QueuedInputIntent } from '../transport/queuedInputJournal';
import type { DraftStorage } from '../draftStorage';
import type { InputMessage, MessageRequest, QueueChange, SavedInput } from './input';

/** Where this tab keeps its records about one Agent. */
export interface RecordPlace {
  readonly storage: DraftStorage;
  /** The record that names the protocol. All other names start with it. */
  readonly key: string;
  readonly user: string;
  readonly agent: string;
  readonly epoch: string;
}

export const earlierKeys = ({ key, epoch }: RecordPlace) => ({
  interruption: `${key}:interruption:${epoch}`,
  suggestion: `${key}:suggestion:${epoch}`,
  queued: `${key}:queued-inputs:${epoch}`,
  unapplied: `${key}:queued-inputs:${epoch}:unapplied`,
});

/**
 * What a version of this page without `savedMessages` left without an answer. Such records exist
 * after the update to this version, and again after a rollback. An accepted message is not among
 * them, because the server lists it.
 */
export function earlierMessages(place: RecordPlace): Pick<SavedInput, 'messages' | 'changes'> {
  const { storage } = place;
  const keys = earlierKeys(place);
  const record = protocolRecord(place);
  if (!record) return { messages: [], changes: [] };
  if (record.transport === 'agui') {
    const journal = new LegacySuggestionJournal(storage, keys.suggestion, noCheck, noKey);
    const saved = journal.read();
    return {
      messages:
        saved?.state === 'pending'
          ? [unanswered(saved.key, saved.input, { kind: 'answer', answer: saved.answerContext })]
          : [],
      changes: [],
    };
  }
  const { input, control } = record;
  const messages: InputMessage[] = [];
  if (input?.state === 'pending') {
    const { key, input: text, answerContext, afterTurnSequence } = input;
    const request: MessageRequest = answerContext
      ? { kind: 'answer', answer: answerContext }
      : { kind: 'message', afterTurn: afterTurnSequence };
    messages.push(unanswered(key, text, request));
  }
  const interruption = new InterruptionJournal(storage, keys.interruption, noCheck).read();
  if (interruption?.receipt === null) {
    const { key, responseId, body } = interruption;
    messages.push(unanswered(key, body.text, { kind: 'interrupt', ...target(responseId, body) }));
  }
  if (control?.body.command.type === 'steer' && control.commandId === null) {
    const { key, responseId, body } = control;
    const request = { kind: 'steer', ...target(responseId, body) } as const;
    messages.push(unanswered(key, control.body.command.text, request));
  }
  const queued = new QueuedInputJournal(storage, keys.queued, noCheck);
  return {
    messages,
    changes: [
      ...queued.read().map(change('unconfirmed')),
      ...queued.unappliedEdits().map(change('refused')),
    ],
  };
}

/** They are in the record of `savedMessages` now. Stop and approvals keep theirs. */
export function forgetEarlierMessages(place: RecordPlace): void {
  const { storage, key } = place;
  const record = protocolRecord(place);
  const steered = record?.control?.body.command.type === 'steer';
  if (record && (record.input || steered)) {
    const control = steered ? null : record.control;
    storage.setItem(key, JSON.stringify({ ...record, input: null, control }));
  }
  for (const name of Object.values(earlierKeys(place))) storage.removeItem(name);
}

export function protocolRecord({ storage, key, agent, epoch }: RecordPlace) {
  const source = storage.getItem(key);
  return source === null ? undefined : parseRecord(source, agent, epoch);
}

/** Without the position that the message was sent from, it can never go out again as it is. */
function unanswered(id: string, text: string, request: MessageRequest): InputMessage {
  return { id, text, request, delivery: { phase: 'unconfirmed' } };
}

function target(
  responseId: string,
  body: { readonly turn_sequence: number; readonly expected_agent_revision: number },
) {
  return { responseId, turn: body.turn_sequence, revision: body.expected_agent_revision };
}

const change =
  (phase: 'unconfirmed' | 'refused') =>
  ({ key, commandId, responseId, revision, text }: QueuedInputIntent): QueueChange => ({
    key,
    commandId,
    responseId,
    revision,
    text,
    phase,
  });

const noCheck = () => {};
const noKey = () => {
  throw new Error('Earlier records are only read here.');
};
