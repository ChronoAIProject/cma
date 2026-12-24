import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { guardAgentTransportIdentity } from '../transport/journal';
import type { RecordPlace } from './earlierMessages';
import { earlierVersion } from './earlierVersion.fixture';
import type { Delivery, InputMessage, MessageRequest, SavedInput } from './input';
import { requireLength } from './messageLength';
import { savedMessages } from './savedMessages';

const text = 'Check the invoices';
/** 256 KiB, because each letter has two bytes. */
const longest = 'ä'.repeat(128 * 1024);
const answer = { turn_sequence: 3, answer_sequence: 5 };
const interrupt = { kind: 'interrupt', responseId: 'response-1', turn: 7, revision: 2 } as const;
const stop = {
  key: 'stop',
  responseId: 'response-1',
  body: { turn_sequence: 7, expected_agent_revision: 2, command: { type: 'cancel' } },
  commandId: null,
} as const;

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

/** Its readers are those that every version before `savedMessages` has. */
const olderVersion = earlierVersion;

/** What such a version reads when it opens an Agent. Each protocol has a journal of its own. */
function readAsOlder(newProtocol: boolean) {
  const older = olderVersion(newProtocol);
  const own = newProtocol
    ? older.interruption.read()?.body.text
    : older.legacySuggestion.read()?.input;
  return [older.read()?.input, own];
}

function records(newProtocol = true) {
  olderVersion(newProtocol);
  const { epoch } = JSON.parse(sessionStorage.getItem('cma:agent-transport:v1:identity')!) as {
    epoch: string;
  };
  const place: RecordPlace = {
    storage: sessionStorage,
    key: 'cma:agent-transport:v1:person-1:agent-1',
    user: 'person-1',
    agent: 'agent-1',
    epoch,
  };
  return savedMessages(place, guardAgentTransportIdentity(sessionStorage), () => {});
}

const message = (
  id: string,
  request: MessageRequest,
  delivery: Delivery = { phase: 'unconfirmed' },
): InputMessage => ({ id, text, request, from: { signIn: 'sign-in-1', after: 10 }, delivery });
const input = (...messages: readonly InputMessage[]): SavedInput => ({
  messages,
  changes: [],
  settled: [],
});

it.each<Delivery>([
  { phase: 'sending' },
  { phase: 'checking', automatic: true },
  { phase: 'unconfirmed', reason: 'CMA did not answer.' },
  { phase: 'unknown', because: 'moved-on' },
])('shows an older version a message that may have arrived ($phase)', (delivery) => {
  records().write(input(message('key-1', { kind: 'message', afterTurn: 4 }, delivery)));
  expect(olderVersion().read()).toEqual({
    key: 'key-1',
    input: text,
    afterTurnSequence: 4,
    state: 'pending',
    receipt: null,
  });
});

it('shows it an answer to a question', () => {
  records().write(input(message('key-1', { kind: 'answer', answer })));
  expect(olderVersion().read()).toMatchObject({
    key: 'key-1',
    input: text,
    answerContext: answer,
    state: 'pending',
  });
});

it('shows it a message that interrupts, and leaves the ordinary one next to it', () => {
  records().write(input(message('key-1', interrupt), message('key-2', { kind: 'message' })));
  expect(olderVersion().interruption.read()).toEqual({
    key: 'key-1',
    responseId: 'response-1',
    body: { turn_sequence: 7, expected_agent_revision: 2, text },
    receipt: null,
  });
  expect(olderVersion().read()).toMatchObject({ key: 'key-2', state: 'pending' });
});

it('shows it an answer on the older protocol, which has no place for other messages', () => {
  const messages = [message('key-1', { kind: 'answer', answer })];
  records(false).write(input(...messages, message('key-2', { kind: 'message' })));
  expect(olderVersion().selected()).toBe('agui');
  expect(olderVersion().legacySuggestion.read()).toEqual({
    key: 'key-1',
    input: text,
    answerContext: answer,
    state: 'pending',
    receipt: null,
  });
});

it('shows it the last of several messages', () => {
  records().write(
    input(message('key-1', { kind: 'message' }), message('key-2', { kind: 'message' })),
  );
  expect(olderVersion().read()?.key).toBe('key-2');
});

it.each<readonly InputMessage[]>([
  [],
  [message('key-1', { kind: 'message' }, { phase: 'refused' })],
  [message('key-1', { kind: 'message' }, { phase: 'accepted', commandId: 'command-1' })],
  [
    message(
      'key-1',
      { kind: 'message' },
      { phase: 'ended', commandId: 'command-1', outcome: 'expired' },
    ),
  ],
])('no longer shows it a message that has an answer', (...answered) => {
  const saved = records();
  saved.write(input(message('key-1', { kind: 'message' }), message('key-2', interrupt)));
  saved.write(input(...answered));
  expect(olderVersion().read()).toBeNull();
  expect(olderVersion().interruption.read()).toBeNull();
});

it('leaves Stop alone', () => {
  const saved = records();
  olderVersion().retainControl(stop);
  saved.write(input(message('key-1', { kind: 'message' })));
  expect(olderVersion().readControl()).toEqual(stop);
  saved.write(input());
  expect(olderVersion().readControl()).toEqual(stop);
});

it('never comes back from an older record', () => {
  records().write(input(message('key-1', { kind: 'message' })));
  expect(
    records()
      .read()
      .messages.map(({ id }) => id),
  ).toEqual(['key-1']);
  records().write(input());
  expect(records().read().messages).toEqual([]);
});

it('writes nothing that the readers of the older version refuse', () => {
  const requests: readonly MessageRequest[] = [
    { kind: 'message' },
    { kind: 'message', afterTurn: 4 },
    { kind: 'answer', answer },
    interrupt,
  ];
  const deliveries: readonly Delivery[] = [
    { phase: 'sending' },
    { phase: 'checking' },
    { phase: 'unconfirmed' },
    { phase: 'unknown', because: 'key-taken' },
    { phase: 'refused' },
    { phase: 'accepted', commandId: 'command-1' },
    { phase: 'ended', commandId: 'command-1', outcome: 'expired' },
  ];
  for (const newProtocol of [true, false])
    for (const request of requests)
      for (const delivery of deliveries)
        for (const content of [text, longest]) {
          sessionStorage.clear();
          const saved = records(newProtocol);
          saved.write(input({ ...message('key-1', request, delivery), text: content }));
          const what = `${request.kind}, ${delivery.phase}, ${newProtocol ? 'new' : 'old'}`;
          expect(() => readAsOlder(newProtocol), what).not.toThrow();
        }
});

it.each<[string, boolean, MessageRequest, RegExp]>([
  ['a message', true, { kind: 'message' }, /pending message could not be recovered/],
  ['an answer', true, { kind: 'answer', answer }, /pending message could not be recovered/],
  ['an interruption', true, interrupt, /Invalid retained interruption text/],
  ['an answer in the older protocol', false, { kind: 'answer', answer }, /suggestion is invalid/],
])(
  'takes %s only up to the length that an older version reads',
  (_, newProtocol, request, refusal) => {
    const saved = records(newProtocol);
    const write = (content: string) =>
      saved.write(input({ ...message('key-1', request), text: content }));
    write(longest);
    expect(readAsOlder(newProtocol)).toContain(longest);
    expect(() => requireLength(longest)).not.toThrow();
    write(`${longest}a`);
    expect(() => readAsOlder(newProtocol)).toThrow(refusal);
    expect(() => requireLength(`${longest}a`)).toThrow('longer than 256 KB');
  },
);

it('goes on without the copy when the browser refuses it, but repeats nothing', () => {
  const saved = records();
  saved.write(input(message('key-1', { kind: 'message' })));
  const { setItem } = Storage.prototype;
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (this: Storage, key, value) {
    if (value.includes('key-2') && !key.includes(':messages:'))
      throw new DOMException('Full', 'QuotaExceededError');
    setItem.call(this, key, value);
  });
  const next = input(message('key-2', { kind: 'message' }));
  expect(() => saved.write(next)).not.toThrow();
  // It looks as if an older version had been open, so nobody knows what was sent there.
  expect(saved.read()).toEqual({ ...next, messages: [{ ...next.messages[0]!, from: undefined }] });
  // A message that has its answer would mislead the older version more than none.
  expect(olderVersion().read()).toBeNull();
});

it('does not write the copy when the message itself could not be saved', () => {
  const saved = records();
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  expect(() => saved.write(input(message('key-1', { kind: 'message' })))).toThrow('Full');
  expect(olderVersion().read()).toBeNull();
});
