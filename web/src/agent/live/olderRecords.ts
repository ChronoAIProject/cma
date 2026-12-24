import {
  earlierKeys,
  forgetEarlierMessages,
  protocolRecord,
  type RecordPlace,
} from './earlierMessages';
import type { InputMessage, SavedInput } from './input';

/**
 * A version of this page without `savedMessages` cannot read its record. After a rollback it
 * would hide a message that may have arrived, and the person would send it a second time. So
 * the last such message is also saved in the form that those versions read. This version never
 * uses it. It is a copy, and without it everything goes on.
 *
 * Those versions have no place for an ordinary message on the older protocol, and none for a
 * second message of the same kind.
 *
 * Delete this file when no rollback to such a version is possible any more.
 */
export function writeOlderRecords(place: RecordPlace, { messages }: SavedInput): void {
  try {
    // First, so that a full storage cannot leave the message before this one here.
    forgetEarlierMessages(place);
    const record = protocolRecord(place);
    if (!record) return;
    const { storage, key } = place;
    const { interruption, suggestion } = earlierKeys(place);
    const open = messages.filter(mayHaveArrived);
    if (record.transport === 'agui') {
      save(storage, suggestion, open.flatMap(answer).at(-1));
      return;
    }
    save(storage, interruption, open.flatMap(interrupting).at(-1));
    const input = open.flatMap((row) => [...answer(row), ...ordinary(row)]).at(-1);
    save(storage, key, input && { ...record, input });
  } catch {
    // The record of `savedMessages` is complete without this copy.
  }
}

const mayHaveArrived = ({ delivery: { phase } }: InputMessage) =>
  phase !== 'refused' && phase !== 'accepted' && phase !== 'ended';

function save(storage: RecordPlace['storage'], key: string, value: object | undefined) {
  if (value) storage.setItem(key, JSON.stringify(value));
}

const pending = { state: 'pending', receipt: null } as const;

function ordinary({ id: key, text: input, request }: InputMessage) {
  return request?.kind === 'message'
    ? [{ key, input, afterTurnSequence: request.afterTurn, ...pending }]
    : [];
}

function answer({ id: key, text: input, request }: InputMessage) {
  return request?.kind === 'answer'
    ? [{ key, input, answerContext: request.answer, ...pending }]
    : [];
}

function interrupting({ id: key, text, request }: InputMessage) {
  if (request?.kind !== 'interrupt') return [];
  const { responseId, turn, revision } = request;
  const body = { turn_sequence: turn, expected_agent_revision: revision, text };
  return [{ key, responseId, body, receipt: null }];
}
