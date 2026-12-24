import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { agentTransportJournal, clearAgentTransport } from '../transport/journal';
import type { RecordPlace } from './earlierMessages';
import { noInput, repeatable, restoredInput, type InputMessage, type SavedInput } from './input';
import { savedMessages } from './savedMessages';

const text = 'Check the invoices';
const queued = { responseId: 'response-2', commandId: 'command-2', revision: 3, original: 'Old' };
const message: InputMessage = {
  id: 'new-1',
  text,
  request: { kind: 'message', afterTurn: 4 },
  from: { signIn: 'sign-in-1', after: 10 },
  delivery: { phase: 'unconfirmed', reason: 'CMA did not answer.' },
};
const saved: SavedInput = {
  retryAt: 5000,
  messages: [message, { ...message, id: 'new-2', delivery: { phase: 'refused' }, inBox: true }],
  changes: [{ key: 'change-1', commandId: 'c', responseId: 'r', revision: 2, phase: 'refused' }],
  settled: ['command-1'],
};
const empty: SavedInput = { messages: [], changes: [], settled: [] };

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

/** What a version before `savedMessages` does, with that version's own code. */
function earlierVersion(newProtocol = true) {
  let keys = 0;
  const journal = agentTransportJournal(
    sessionStorage,
    'person-1',
    'agent-1',
    () => `old-${++keys}`,
  );
  journal.select(newProtocol);
  return journal;
}

function place(): RecordPlace {
  const { epoch } = JSON.parse(sessionStorage.getItem('cma:agent-transport:v1:identity')!) as {
    epoch: string;
  };
  return {
    storage: sessionStorage,
    key: 'cma:agent-transport:v1:person-1:agent-1',
    agent: 'agent-1',
    epoch,
  };
}

const open = () => savedMessages(place());

it('keeps everything over a reload', () => {
  earlierVersion();
  open().write(saved);
  expect(open().read()).toEqual(saved);
});

it('starts empty', () => {
  earlierVersion();
  expect(open().read()).toEqual(empty);
});

it('is cleared by the sign-out of an earlier version', () => {
  earlierVersion();
  const records = open();
  records.write(saved);
  clearAgentTransport(sessionStorage);
  expect(records.read()).toEqual(empty);
  expect(JSON.stringify({ ...sessionStorage })).not.toContain(text);
});

it('refuses to go on when the browser does not save the message', () => {
  earlierVersion();
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  expect(() => open().write(saved)).toThrow('Full');
});

it('starts empty when the record is damaged', () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  earlierVersion();
  for (const damaged of ['{', 'null', '{"messages":1}']) {
    sessionStorage.setItem(`${place().key}:messages:${place().epoch}`, damaged);
    expect(open().read()).toEqual(empty);
  }
  expect(warn).toHaveBeenCalledTimes(3);
});

const cancel = { turn_sequence: 7, expected_agent_revision: 2 };
const answer = { turn_sequence: 3, answer_sequence: 5 };
type Journal = ReturnType<typeof earlierVersion>;
const lost: readonly [string, boolean, (journal: Journal) => void, InputMessage['request']][] = [
  [
    'message',
    true,
    (journal) => void journal.retain(text, undefined, 4),
    { kind: 'message', afterTurn: 4 },
  ],
  ['answer', true, (journal) => void journal.retain(text, answer), { kind: 'answer', answer }],
  [
    'message that interrupts',
    true,
    (journal) =>
      void journal.interruption.retain({
        key: 'old-key',
        responseId: 'response-1',
        body: { ...cancel, text },
        receipt: null,
      }),
    { kind: 'interrupt', responseId: 'response-1', turn: 7, revision: 2 },
  ],
  [
    'message that steers',
    true,
    (journal) =>
      void journal.retainControl({
        key: 'old-key',
        responseId: 'response-1',
        body: { ...cancel, command: { type: 'steer', text } },
        commandId: null,
      }),
    { kind: 'steer', responseId: 'response-1', turn: 7, revision: 2 },
  ],
  [
    'answer on the older protocol',
    false,
    (journal) => void journal.legacySuggestion.retain(text, answer),
    { kind: 'answer', answer },
  ],
];

it.each(lost)('takes over an unanswered %s from before the update, once', (...given) => {
  const [, newProtocol, send, request] = given;
  send(earlierVersion(newProtocol));
  const input = open().read();
  expect(input.messages).toEqual([
    { id: expect.any(String), text, request, delivery: { phase: 'unconfirmed' } },
  ]);
  // Nobody knows where that version stood, so its message never goes out again by itself.
  const state = { ...noInput, ...restoredInput(input) };
  expect(repeatable(state, input.messages[0]!.id, 'sign-in-1')).toBe('not-recorded');

  open().write(empty);
  expect(open().read()).toEqual(empty);
});

it('leaves an accepted message to the server, which lists it', () => {
  const journal = earlierVersion();
  const { key } = journal.retain(text);
  journal.accepted(key, { responseId: 'response-1', commandId: 'command-1' });
  expect(open().read()).toEqual(empty);
});

it('takes over edits and removals of waiting messages', () => {
  const journal = earlierVersion();
  const removal = { ...queued, key: 'removal', action: 'remove' } as const;
  const edit = {
    ...queued,
    key: 'edit',
    responseId: 'response-3',
    commandId: 'command-3',
    action: 'edit',
    text: 'New',
  } as const;
  journal.queuedInputs.retain(removal);
  journal.queuedInputs.retain(edit);
  journal.queuedInputs.settle(edit, true);
  const row = ({ key, commandId, responseId, revision }: typeof removal | typeof edit) => ({
    key,
    commandId,
    responseId,
    revision,
  });
  const { changes } = open().read();
  expect(changes).toEqual([
    { ...row(removal), text: undefined, phase: 'unconfirmed' },
    { ...row(edit), text: 'New', phase: 'refused' },
  ]);
  expect(open().read().changes).toHaveLength(2);
  open().write(empty);
  expect(open().read()).toEqual(empty);
});

it('also finds what an earlier version sent after a rollback', () => {
  earlierVersion();
  open().write({ ...saved, messages: [] });
  earlierVersion().retain('Sent after the rollback');
  const { messages, settled } = open().read();
  expect(messages.map((row) => row.text)).toEqual(['Sent after the rollback']);
  expect(settled).toEqual(saved.settled);
});

it('leaves a Stop of an earlier version alone', () => {
  const journal = earlierVersion();
  const stop = {
    key: 'stop',
    responseId: 'response-1',
    body: { ...cancel, command: { type: 'cancel' } },
    commandId: null,
  } as const;
  journal.retain(text);
  journal.retainControl(stop);
  open().read();
  open().write(empty);
  expect(earlierVersion().readControl()).toEqual(stop);
});
