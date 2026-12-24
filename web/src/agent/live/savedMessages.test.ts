import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { agentTransportJournal, clearAgentTransport } from '../transport/journal';
import type { RecordPlace } from './earlierMessages';
import { readAgentDraft, saveAgentDraft, type DraftValue } from '../draftStorage';
import {
  changeInput,
  composer,
  messageView,
  restoredInput,
  type Input,
  type InputEvent,
  type InputMessage,
  type SavedInput,
} from './input';
import { checkMessage, continueMessage } from './inputDelivery';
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
  const journal = agentTransportJournal(sessionStorage, 'person-1', 'agent-1', () => 'old-key');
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
    user: 'person-1',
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
  expect(open().read().messages).toEqual([
    { id: 'old-key', text, request, delivery: { phase: 'unconfirmed' } },
  ]);
  open().write(empty);
  expect(open().read()).toEqual(empty);
});

it.each(lost)(
  'unlocks a tab that an earlier version locked with an unanswered %s, and never sends it',
  async (...given) => {
    const [, newProtocol, send] = given;
    send(earlierVersion(newProtocol));
    let input: Input = restoredInput(open().read());
    const requests: string[] = [];
    const report = (event: InputEvent) => void (input = changeInput(input, event, 0));
    const owner = {
      state: () => input,
      report,
      request: (press: InputEvent) => {
        const before = input;
        report(press);
        return input !== before;
      },
      signIn: () => 'sign-in-1',
      restore: () => true,
    };
    const server = {
      find: async () => void requests.push('look up'),
      refresh: async () => void requests.push('read'),
      submit: async () => {
        requests.push('send');
        return { commandId: 'command-1' };
      },
    };
    const view = () => messageView(input, input.messages[0]!, 0);
    expect(composer(input, 0)).toEqual({ canSend: true });

    await checkMessage(owner, server, 'old-key');
    expect(requests).toEqual(['look up']);
    expect(composer(input, 0)).toEqual({ canSend: true });
    expect(view()).toMatchObject({
      status: 'Awaiting confirmation',
      actions: [{ label: 'Try again', enabled: true }, { label: 'Dismiss' }],
    });

    // Nobody knows where that version stood, so not even a press sends it a second time.
    await continueMessage(owner, server, 'old-key');
    expect(requests).toEqual(['look up', 'look up', 'read']);
    expect(composer(input, 0)).toEqual({ canSend: true });
    expect(input.messages[0]!.text).toBe(text);
    expect(view()).toMatchObject({
      status: 'Not confirmed',
      actions: [{ label: 'Restore to draft', enabled: true }, { label: 'Dismiss' }],
    });
    expect(view().text).toContain('It was sent from an earlier version of this page.');
  },
);

describe('the message box that an earlier version left', () => {
  const box = { revision: 'draft-1', content: text, attachments: [], commandKey: 'old-key' };
  const inBox = () => readAgentDraft('person-1', 'agent-1', sessionStorage).content;
  const leave = (draft: Partial<DraftValue> = {}) => {
    earlierVersion().retain(text);
    saveAgentDraft('person-1', 'agent-1', { ...box, ...draft }, sessionStorage);
  };

  it('no longer has the text of a message that is shown with this text', () => {
    leave();
    expect(open().read().messages).toMatchObject([
      { id: 'old-key', text, delivery: { phase: 'unconfirmed' } },
    ]);
    expect(inBox()).toBe('');
  });

  it.each<[string, Partial<DraftValue>]>([
    ['another text', { content: 'Another thought', commandKey: undefined }],
    ['a text that differs from the message', { content: `${text}, please` }],
    ['the text of another message', { commandKey: 'another-key' }],
  ])('keeps %s', (_, draft) => {
    leave(draft);
    expect(open().read().messages).toHaveLength(1);
    expect(inBox()).toBe(draft.content ?? text);
  });

  it('keeps the text when the message cannot be saved here', () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    leave();
    const { setItem } = Storage.prototype;
    const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('Full', 'QuotaExceededError');
    });
    expect(open().read().messages).toHaveLength(1);
    expect(inBox()).toBe(text);
    // Nothing can be sent before the browser saves again, and then the text is taken out first.
    const records = open();
    const input = records.read();
    expect(() => records.write(input)).toThrow('Full');
    full.mockImplementation(function (this: Storage, key, value) {
      setItem.call(this, key, value);
    });
    records.write(input);
    expect(inBox()).toBe('');
  });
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
