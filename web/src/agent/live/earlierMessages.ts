import { InterruptionJournal } from '../transport/interruptionJournal';
import { parseRecord } from '../transport/journalRecord';
import { LegacySuggestionJournal } from '../transport/legacySuggestionJournal';
import {
  QueuedInputJournal,
  quietOutcome,
  type ManagedQueuedCommand,
  type QueuedInputIntent,
} from '../transport/queuedInputJournal';
import type { DraftStorage } from '../draftStorage';
import type {
  Accepted,
  AdmittedInput,
  InputMessage,
  MessageRequest,
  OwnMessage,
  QueueChange,
  SavedInput,
} from './input';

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
  queuedTexts: `${key}:queued-inputs:${epoch}:confirmed`,
  unapplied: `${key}:queued-inputs:${epoch}:unapplied`,
});

/**
 * What a version of this page without `savedMessages` knew and the conversation may not show.
 * Such records exist after the update to this version, and again after a rollback. An accepted
 * message is among them. It can end without running, and then the server lists it no longer.
 */
export function earlierMessages(place: RecordPlace): Pick<SavedInput, 'messages' | 'changes'> {
  const { storage } = place;
  const keys = earlierKeys(place);
  const record = protocolRecord(place);
  if (!record) return { messages: [], changes: [] };
  if (record.transport === 'agui') {
    const saved = new LegacySuggestionJournal(storage, keys.suggestion, noCheck, noKey).read();
    // An accepted one has ended, because nobody can ask this protocol what became of it.
    if (!saved || saved.receipt) return { messages: [], changes: [] };
    const { key, input, answerContext } = saved;
    const message = sent(key, input, { kind: 'answer', answer: answerContext }, null);
    return { messages: [message], changes: [] };
  }
  const { input, control } = record;
  const own: OwnMessage[] = [];
  if (input) {
    const { key, input: text, answerContext, afterTurnSequence, receipt } = input;
    const request: MessageRequest = answerContext
      ? { kind: 'answer', answer: answerContext }
      : { kind: 'message', afterTurn: afterTurnSequence };
    own.push(sent(key, text, request, receipt));
  }
  const interruption = new InterruptionJournal(storage, keys.interruption, noCheck).read();
  if (interruption) {
    const { key, responseId, body, receipt } = interruption;
    own.push(sent(key, body.text, { kind: 'interrupt', ...target(responseId, body) }, receipt));
  }
  if (control?.body.command.type === 'steer') {
    const { key, responseId, body, commandId } = control;
    const request = { kind: 'steer', ...target(responseId, body) } as const;
    const admitted = commandId === null ? null : { commandId };
    own.push(sent(key, control.body.command.text, request, admitted));
  }
  const queued = new QueuedInputJournal(storage, keys.queued, noCheck);
  return {
    messages: withQueue(own, queued),
    changes: [
      ...queued.read().map(change('unconfirmed')),
      ...queued.unappliedEdits().map(change('refused')),
    ],
  };
}

/** That version saved the text of everything in the queue, but not who sent it. */
function withQueue(own: readonly OwnMessage[], queued: QueuedInputJournal): InputMessage[] {
  const texts = queued.confirmedEdits();
  const proofs = queued.observations();
  const dismissed = queued.dismissedExpiries();
  const accepted = new Map<string, InputMessage & { readonly delivery: Accepted }>();
  const add = (commandId: string, text: string) => {
    if (!accepted.has(commandId))
      accepted.set(commandId, {
        id: commandId,
        text,
        delivery: { phase: 'accepted', commandId },
      });
  };
  for (const commandId of proofs.keys()) {
    const text = texts.get(commandId)?.text;
    if (text !== undefined) add(commandId, text);
  }
  for (const { commandId, original } of [...queued.read(), ...queued.unappliedEdits()])
    add(commandId, original);
  const unanswered: OwnMessage[] = [];
  for (const message of own) {
    const { delivery } = message;
    if (delivery.phase !== 'accepted') {
      unanswered.push(message);
      continue;
    }
    const text = texts.get(delivery.commandId)?.text ?? message.text;
    accepted.set(delivery.commandId, { ...message, text, delivery });
  }
  const open = [...accepted.values()].flatMap((message): InputMessage[] => {
    const proof = proofs.get(message.delivery.commandId);
    if (proof && isOver(proof, dismissed)) return [];
    return [
      proof?.delivered ? { ...message, delivery: { ...message.delivery, started: true } } : message,
    ];
  });
  return [...open, ...unanswered];
}

/** That version has seen the end, and nothing is left to say about it. */
function isOver(
  { commandId, responseId, delivered, outcome }: ManagedQueuedCommand,
  dismissed: ReadonlySet<string>,
) {
  return (
    quietOutcome(outcome) ||
    (delivered && outcome?.terminal) ||
    dismissed.has(JSON.stringify([commandId, responseId]))
  );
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
function sent(
  id: string,
  text: string,
  request: MessageRequest,
  receipt: AdmittedInput | null,
): OwnMessage {
  if (!receipt) return { id, text, request, delivery: { phase: 'unconfirmed' } };
  const { commandId, controlId } = receipt;
  return { id, text, request, delivery: { phase: 'accepted', commandId, controlId } };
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
