import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { IdentityChangedError } from '../transport/identity';
import {
  agentTransportJournal,
  clearAgentTransport,
  guardAgentTransportIdentity,
} from '../transport/journal';
import type { ManagedQueuedCommand } from '../transport/queuedInputJournal';
import { readAgentDraft, saveAgentDraft, type DraftValue } from '../draftStorage';
import type { RecordPlace } from './earlierMessages';
import { earlierVersion } from './earlierVersion.fixture';
import {
  changeInput,
  composer,
  messageView,
  onScreen,
  restoredInput,
  type Input,
  type InputEvent,
  type MessageRequest,
  type OwnMessage,
  type QueueRow,
  type SavedInput,
} from './input';
import { checkMessage, continueMessage, type InputServer } from './inputDelivery';
import { InputStore } from './InputStore';
import { savedMessages } from './savedMessages';

const text = 'Check the invoices';
const queued = { responseId: 'response-2', commandId: 'command-2', revision: 3, original: 'Old' };
const message: OwnMessage = {
  id: 'new-1',
  text,
  request: { kind: 'message', afterTurn: 4 },
  from: { signIn: 'sign-in-1', after: 10 },
  delivery: { phase: 'unconfirmed', reason: 'CMA did not answer.' },
};
const saved: SavedInput = {
  retryAt: 5000,
  messages: [message, { ...message, id: 'new-2', delivery: { phase: 'refused' } }],
  inBox: 'new-2',
  changes: [{ key: 'change-1', commandId: 'c', responseId: 'r', revision: 2, phase: 'refused' }],
  settled: [
    { commandId: 'command-1', own: true },
    { own: true, hidden: 'for-good', text: 'Put away without an answer' },
  ],
};
const empty: SavedInput = { messages: [], changes: [], settled: [] };

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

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

const open = (unreadable = () => {}) =>
  savedMessages(place(), guardAgentTransportIdentity(sessionStorage), unreadable);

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

it('is not brought back by an answer that comes after the sign-out', () => {
  earlierVersion();
  const records = open();
  records.write(saved);
  clearAgentTransport(sessionStorage);
  expect(() => records.write(saved)).toThrow(IdentityChangedError);
  expect(JSON.stringify({ ...sessionStorage })).not.toContain(text);
  // Not while somebody else is signed in, either.
  agentTransportJournal(sessionStorage, 'person-2', 'agent-1', () => 'other-key').select(true);
  expect(() => records.write(saved)).toThrow(IdentityChangedError);
  expect(JSON.stringify({ ...sessionStorage })).not.toContain(text);
});

it('refuses to go on when the browser does not save the message', () => {
  earlierVersion();
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  expect(() => open().write(saved)).toThrow('Full');
});

it('writes its record only when something in it has changed', () => {
  earlierVersion();
  const records = open();
  records.write(saved);
  const [key] = Object.keys(sessionStorage).filter((name) => name.includes(':messages:'));
  sessionStorage.setItem(key!, 'from elsewhere');
  // For example the message box that is locked while the page is left.
  records.write({ ...saved });
  expect(sessionStorage.getItem(key!)).toBe('from elsewhere');
  records.write({ ...saved, inBox: undefined });
  expect(open().read()).toEqual({ ...saved, inBox: undefined });
});

it('tries again with the same record after the browser has refused it', () => {
  earlierVersion();
  const records = open();
  const refuse = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  expect(() => records.write(saved)).toThrow('Full');
  refuse.mockRestore();
  records.write(saved);
  expect(open().read()).toEqual(saved);
});

it('starts empty and says so when the record is damaged or of another version', () => {
  earlierVersion();
  const unreadable = vi.fn();
  open(unreadable).read();
  expect(unreadable).not.toHaveBeenCalled();
  const later = JSON.stringify({ ...saved, version: 2 });
  for (const damaged of ['{', 'null', '{"messages":1}', later]) {
    sessionStorage.setItem(`${place().key}:messages:${place().epoch}`, damaged);
    expect(open(unreadable).read()).toEqual(empty);
  }
  expect(unreadable).toHaveBeenCalledTimes(4);
});

const cancel = { turn_sequence: 7, expected_agent_revision: 2 };
const answer = { turn_sequence: 3, answer_sequence: 5 };
type Journal = ReturnType<typeof earlierVersion>;
const lost: readonly [string, boolean, (journal: Journal) => void, OwnMessage['request']][] = [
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
    const [, newProtocol, send, { kind }] = given;
    send(earlierVersion(newProtocol));
    let input: Input = restoredInput(open().read());
    // The server has no question about the other two.
    const lookUp = kind === 'message' || kind === 'answer' ? ['look up'] : [];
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
      accountChanged: () => undefined,
    };
    const server = {
      check: async () => undefined,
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
    expect(requests).toEqual(lookUp);
    expect(composer(input, 0)).toEqual({ canSend: true });
    expect(view()).toMatchObject({
      status: 'Awaiting confirmation',
      actions: [{ label: 'Try again', enabled: true }, { label: 'Dismiss' }],
    });

    // Nobody knows where that version stood, so not even a press sends it a second time.
    await continueMessage(owner, server, 'old-key');
    expect(requests).toEqual([...lookUp, ...lookUp, 'read']);
    expect(composer(input, 0)).toEqual({ canSend: true });
    expect(input.messages[0]!.text).toBe(text);
    expect(view()).toMatchObject({
      status: 'Not confirmed',
      actions: [{ label: 'Restore to draft', enabled: true }, { label: 'Dismiss' }],
    });
    expect(view().text).toContain('This tab has no complete record of it.');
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

describe('an accepted message from before the update', () => {
  type Known = Omit<ManagedQueuedCommand, 'commandId' | 'responseId'>;
  /** What that version saves about a message in the queue, whoever sent it. */
  const seen = (journal: Journal, number: number, queuedText: string, known: Known = {}) => {
    const ids = {
      commandId: `command-${String(number)}`,
      responseId: `response-${String(number)}`,
    };
    const edit = { ...ids, revision: 1, text: queuedText };
    journal.queuedInputs.remember({ ...ids, ...known }, edit);
    return ids;
  };
  /** Sends the text of this tab, which the server admits as the first command. */
  const send = (journal: Journal) => {
    const { key } = journal.retain(text);
    journal.accepted(key, { responseId: 'response-1', commandId: 'command-1' });
  };
  const after = (...events: readonly InputEvent[]) => {
    const input = events.reduce(
      (state, event) => changeInput(state, event, 0),
      restoredInput(open().read()),
    );
    open().write(input);
    // A new page reads the conversation again.
    const reloaded = events
      .filter(({ type }) => type === 'conversation')
      .reduce((state, event) => changeInput(state, event, 0), restoredInput(open().read()));
    return onScreen(reloaded).others.map((row) => {
      const { status, actions } = messageView(reloaded, row, 0);
      return [row.text, status, ...actions.map(({ label }) => label)];
    });
  };
  const ended = (number: number, outcome: 'expired' | 'ran' | 'uncertain'): InputEvent => ({
    type: 'ended',
    commandId: `command-${String(number)}`,
    outcome,
  });
  const starts: InputEvent = {
    type: 'conversation',
    messages: [{ sequence: 9, text, commandId: 'command-1' }],
  };

  it('says with its text that it has expired, also if another tab sent it', () => {
    const journal = earlierVersion();
    send(journal);
    seen(journal, 1, text);
    seen(journal, 2, 'From another tab');
    expect(after(ended(1, 'expired'), ended(2, 'expired'))).toEqual([
      [text, 'Expired before starting', 'Restore to draft', 'Dismiss'],
      ['From another tab', 'Expired before starting', 'Restore to draft', 'Dismiss'],
    ]);
  });

  it('has the text of its last edit', () => {
    const journal = earlierVersion();
    send(journal);
    seen(journal, 1, 'Edited');
    expect(after(ended(1, 'expired'))[0]).toContain('Edited');
  });

  it('says nothing if it ran in the meantime', () => {
    const journal = earlierVersion();
    send(journal);
    seen(journal, 2, 'From another tab');
    expect(after(starts, ended(1, 'ran'), ended(2, 'ran'))).toEqual([]);
    expect(open().read().messages).toEqual([]);
  });

  it('says that its run was lost, if that version did not know it yet', () => {
    const journal = earlierVersion();
    send(journal);
    seen(journal, 1, text, { delivered: true, outcome: { kind: 'running', terminal: false } });
    expect(after()).toEqual([]);
    expect(after(starts, ended(1, 'uncertain'))).toEqual([
      [text, expect.stringContaining('We can’t tell what the Agent did'), 'Dismiss'],
    ]);
  });

  it.each<[string, Known]>([
    ['ran', { delivered: true, outcome: { kind: 'completed', terminal: true } }],
    ['was removed', { outcome: { kind: 'cancelled', terminal: true } }],
    ['lost its run', { delivered: true, outcome: { kind: 'uncertain', terminal: true } }],
  ])('is over if that version saw that it %s', (_, known) => {
    const journal = earlierVersion();
    send(journal);
    seen(journal, 1, text, known);
    expect(open().read()).toEqual(empty);
  });

  it('does not come back if its end was dismissed, before the update or after it', () => {
    const journal = earlierVersion();
    send(journal);
    const { commandId, responseId } = seen(journal, 1, text, {
      outcome: { kind: 'expired', terminal: true },
    });
    expect(open().read().messages).toHaveLength(1);
    expect(
      after(ended(1, 'expired'), { type: 'discarded', id: open().read().messages[0]!.id }),
    ).toEqual([]);

    sessionStorage.clear();
    const other = earlierVersion();
    send(other);
    seen(other, 1, text, { outcome: { kind: 'expired', terminal: true } });
    other.queuedInputs.dismissExpiries([JSON.stringify([commandId, responseId])]);
    expect(after(ended(1, 'expired'))).toEqual([]);
  });

  it('does not come back after its end, although that version still has it', () => {
    const journal = earlierVersion();
    send(journal);
    expect(after(ended(1, 'ran'))).toEqual([]);
    send(journal);
    seen(journal, 1, text);
    expect(open().read().messages).toEqual([]);
  });

  it('is taken over once, although that version goes on saving what it sees', () => {
    const journal = earlierVersion();
    send(journal);
    seen(journal, 1, text);
    expect(after(ended(1, 'expired'))).toHaveLength(1);
    seen(journal, 1, text);
    expect(open().read().messages).toHaveLength(1);
  });
});

const accepted = (id: string, request: OwnMessage['request'], commandId: string, more = {}) => [
  { id, text, request, delivery: { phase: 'accepted', commandId, ...more } },
];
it('takes over an accepted interruption with the command that stops the response', () => {
  const journal = earlierVersion();
  journal.interruption.retain({
    key: 'old-key',
    responseId: 'response-1',
    body: { ...cancel, text },
    receipt: null,
  });
  const receipt = { controlId: 'command-2', commandId: 'command-3', responseId: 'response-3' };
  journal.interruption.accepted('old-key', receipt);
  const request = { kind: 'interrupt', responseId: 'response-1', turn: 7, revision: 2 } as const;
  expect(open().read().messages).toEqual(
    accepted('old-key', request, 'command-3', { controlId: 'command-2' }),
  );
});

it('takes over an accepted steering message', () => {
  const journal = earlierVersion();
  journal.retainControl({
    key: 'old-key',
    responseId: 'response-1',
    body: { ...cancel, command: { type: 'steer', text } },
    commandId: null,
  });
  journal.acceptedControl('old-key', 'command-4');
  const request = { kind: 'steer', responseId: 'response-1', turn: 7, revision: 2 } as const;
  expect(open().read().messages).toEqual(accepted('old-key', request, 'command-4'));
});

it('leaves out an accepted answer on the older protocol, because nobody can ask for its end', () => {
  const journal = earlierVersion(false);
  const { key } = journal.legacySuggestion.retain(text, answer);
  journal.legacySuggestion.accepted(key, '7');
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
  journal.queuedInputs.refused(edit);
  const row = ({ key, commandId, responseId, revision }: typeof removal | typeof edit) => ({
    key,
    commandId,
    responseId,
    revision,
  });
  const { changes, messages } = open().read();
  // Each belongs to a message, so that its end is noticed.
  expect(messages).toMatchObject([
    { id: 'command-2', text: 'Old' },
    { id: 'command-3', text: 'Old' },
  ]);
  expect(changes).toEqual([
    { ...row(removal), text: undefined, phase: 'unconfirmed' },
    { ...row(edit), text: 'New', phase: 'refused' },
  ]);
  expect(open().read().changes).toHaveLength(2);
  open().write(empty);
  expect(open().read()).toEqual(empty);
});

it('shows an unanswered edit from before the update at its message, before any list is read', () => {
  const edit = { ...queued, key: 'edit', action: 'edit', text: 'New' } as const;
  earlierVersion().queuedInputs.retain(edit);
  const input = restoredInput(open().read());
  const { waiting, others } = onScreen(input);
  const { responseId, revision } = queued;
  expect(waiting).toMatchObject([
    { id: 'command-2', text: 'Old', waiting: { responseId, revision, locked: true } },
  ]);
  expect(others).toEqual([]);
  expect(input.changes).toMatchObject([{ commandId: 'command-2', text: 'New' }]);
});

it('also finds what an earlier version sent after a rollback', () => {
  earlierVersion();
  open().write({ ...saved, messages: [] });
  earlierVersion().retain('Sent after the rollback');
  const { messages, settled } = open().read();
  expect(messages.map((row) => row.text)).toEqual(['Sent after the rollback']);
  expect(settled).toEqual(saved.settled);
});

it.each(['unconfirmed', 'refused'] as const)(
  'does not hide what an earlier version sent when a message here is %s',
  (phase) => {
    earlierVersion();
    open().write({ ...empty, messages: [{ ...message, delivery: { phase } }] });
    earlierVersion().interruption.retain({
      key: 'old-key',
      responseId: 'response-1',
      body: { ...cancel, text: 'Sent after the rollback' },
      receipt: null,
    });
    // Twice, because what is not taken over is also removed from the older records.
    for (const { messages } of [open().read(), open().read()])
      expect(messages.map(({ id }) => id)).toEqual([message.id, 'old-key']);
  },
);

describe('a message that was not answered before a rollback', () => {
  const from = { signIn: 'sign-in-1', after: 10 };
  const interrupt = { kind: 'interrupt', responseId: 'response-1', turn: 7, revision: 2 } as const;
  type Journal = ReturnType<typeof earlierVersion>;
  const kinds: readonly [string, boolean, MessageRequest, (journal: Journal) => void][] = [
    ['an ordinary message', true, { kind: 'message' }, (journal) => journal.refused('key-1')],
    ['an answer', true, { kind: 'answer', answer }, (journal) => journal.refused('key-1')],
    ['an interruption', true, interrupt, (journal) => journal.interruption.refused('key-1')],
    [
      'an answer on the older protocol',
      false,
      { kind: 'answer', answer },
      (journal) => journal.legacySuggestion.refused('key-1'),
    ],
  ];

  function leave(request: MessageRequest, newProtocol = true, waiting: readonly QueueRow[] = []) {
    earlierVersion(newProtocol);
    const store = openStore();
    store.report({ type: 'queue', rows: waiting });
    store.report({ type: 'pressed', id: 'key-1', text, request, from, box: true });
    store.report({ type: 'answered', id: 'key-1', result: { state: 'unconfirmed' } });
  }
  const openStore = () =>
    new InputStore(
      open(),
      () => 'sign-in-1',
      () => false,
    );

  /** What this version does with it after the update: it asks by itself, then a person presses. */
  async function continued(
    known: Readonly<Record<string, string>> = {},
    waiting: readonly QueueRow[] = [],
  ) {
    const store = openStore();
    store.report({ type: 'queue', rows: waiting });
    const sent: string[] = [];
    const server: InputServer = {
      check: async () => {},
      find: async ({ id }) => known[id],
      // The conversation shows nothing new, because what was sent in between still waits.
      refresh: async () => store.report({ type: 'conversation', messages: [] }),
      submit: async ({ id }) => {
        sent.push(id);
        return { commandId: `command-of-${id}` };
      },
    };
    await checkMessage(store, server, 'key-1');
    await continueMessage(store, server, 'key-1');
    const { delivery } = store.state().messages.find(({ id }) => id === 'key-1')!;
    return { sent, phase: delivery.phase };
  }

  it.each(kinds)(
    'is %s, and what the tab knew from elsewhere stands only in the new record',
    (_, newProtocol, request) => {
      const other = { responseId: 'response-9', revision: 1, text: 'Other' };
      leave(request, newProtocol, [{ ...other, commandId: 'elsewhere' }]);
      expect(openStore().state().messages).toContainEqual(
        expect.objectContaining({ id: 'key-1', from, others: ['elsewhere'] }),
      );
      const names = Object.entries({ ...sessionStorage })
        .filter(([, value]) => String(value).includes('elsewhere'))
        .map(([name]) => name);
      expect(names).toEqual([expect.stringContaining(':messages:')]);
    },
  );

  it.each(kinds)(
    'is %s that the earlier version saw refused: it never goes out again',
    async (_, newProtocol, request, refuse) => {
      leave(request, newProtocol);
      refuse(earlierVersion(newProtocol));
      expect(await continued()).toEqual({ sent: [], phase: 'unknown' });
      // Also not after another reload, when the copy for the earlier version is back.
      expect(await continued()).toEqual({ sent: [], phase: 'unknown' });
    },
  );

  it('goes out once if the person sent its text again there and that one still waits', async () => {
    leave({ kind: 'message' });
    const journal = earlierVersion();
    journal.refused('key-1');
    const { key } = journal.retain(text);
    const second = { responseId: 'response-2', commandId: 'command-2' };
    journal.accepted(key, second);
    const seen = await continued({ [key]: 'command-2' }, [{ ...second, text, revision: 1 }]);
    expect(seen).toEqual({ sent: [], phase: 'unknown' });
    expect(openStore().state().messages).toMatchObject([
      { id: 'key-1', text, delivery: { phase: 'unknown' } },
      { id: key, text, delivery: { phase: 'accepted', commandId: 'command-2' } },
    ]);
  });

  it.each(kinds)(
    'is %s that nobody touched there: a press sends it again under its key',
    async (_, newProtocol, request) => {
      leave(request, newProtocol);
      expect(await continued()).toEqual({ sent: ['key-1'], phase: 'accepted' });
    },
  );

  it('is accepted when the server knows its key, also after the earlier version was open', async () => {
    leave({ kind: 'message' });
    earlierVersion().refused('key-1');
    expect(await continued({ 'key-1': 'command-1' })).toEqual({ sent: [], phase: 'accepted' });
  });

  it('is no longer shown as an interruption when the conversation has it', () => {
    leave(interrupt);
    earlierVersion().interruption.refused('key-1');
    const store = openStore();
    expect(store.state().messages).toMatchObject([{ id: 'key-1', delivery: { phase: 'unknown' } }]);
    const messages = [{ sequence: 11, text, commandId: 'command-1' }];
    store.report({ type: 'conversation', messages });
    expect(onScreen(store.state())).toEqual({ waiting: [], others: [] });
  });

  it('never goes out again when the earlier version sent something else', async () => {
    leave({ kind: 'message' });
    earlierVersion().interruption.retain({
      key: 'old-key',
      responseId: 'response-1',
      body: { ...cancel, text },
      receipt: null,
    });
    expect(await continued()).toEqual({ sent: [], phase: 'unknown' });
  });

  it('leaves alone what is no longer unanswered', () => {
    earlierVersion();
    const refused = { ...message, id: 'key-2', delivery: { phase: 'refused' } } as const;
    open().write({ ...empty, messages: [message, refused] });
    earlierVersion().refused(message.id);
    const { messages } = open().read();
    expect(messages).toEqual([{ ...message, from: undefined }, refused]);
    expect(messages[1]).toHaveProperty('from', from);
  });
});

it('keeps the first of two edits of one message, one from before and one after a rollback', () => {
  earlierVersion();
  const change = { ...saved.changes[0]!, commandId: 'command-2' };
  open().write({ ...empty, changes: [change] });
  earlierVersion().queuedInputs.retain({ ...queued, key: 'removal', action: 'remove' });
  expect(open().read().changes).toEqual([change]);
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
