import {
  earlierKeys,
  forgetEarlierMessages,
  protocolRecord,
  type RecordPlace,
} from './earlierMessages';
import type { InputMessage, SavedInput } from './input';

type ProtocolRecord = NonNullable<ReturnType<typeof protocolRecord>>;

/**
 * A version of this page without `savedMessages` cannot read its record. After a rollback it
 * would hide a message that may have arrived, and the person would send it a second time. So
 * the last such message is also saved in the form that those versions read. This version only
 * looks whether the copy is still there (`copyIsGone`).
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
    const { suggestion, interruption, input } = copies(record, messages);
    const keys = earlierKeys(place);
    save(place.storage, keys.suggestion, suggestion);
    save(place.storage, keys.interruption, interruption);
    save(place.storage, place.key, input && { ...record, input });
  } catch {
    // The record of `savedMessages` is complete without this copy.
  }
}

/**
 * Whether such a version may have been open since this one saved. It removes a copy when it learns
 * what became of the message, and `found` is what is there now. The person may have sent the text
 * again there. A copy that the browser refused looks the same.
 */
export function copyIsGone(
  place: RecordPlace,
  { messages }: SavedInput,
  found: readonly InputMessage[],
): boolean {
  const record = protocolRecord(place);
  if (!record) return false;
  return Object.values(copies(record, messages)).some(
    (copy) => copy && !found.some(({ id }) => id === copy.key),
  );
}

/** The one message of each kind that such a version has a place for. */
function copies({ transport }: ProtocolRecord, messages: readonly InputMessage[]) {
  const open = messages.filter(mayHaveArrived);
  if (transport === 'agui') return { suggestion: open.flatMap(answer).at(-1) };
  return {
    interruption: open.flatMap(interrupting).at(-1),
    input: open.flatMap((row) => [...answer(row), ...ordinary(row)]).at(-1),
  };
}

export const mayHaveArrived = ({ delivery: { phase } }: InputMessage) =>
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
