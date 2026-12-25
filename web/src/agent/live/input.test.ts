import { describe, expect, it } from 'vitest';
import { retrySentence } from '../../vocabulary/limits';
import {
  changeInput,
  commandOf,
  composer,
  messageView,
  nextKey,
  noInput,
  onScreen,
  perhapsListed,
  perhapsShown,
  repeatable,
  restoredInput,
  savedInput,
  textOf,
  type ChangeResult,
  type Input,
  type InputEvent,
  type InputMessage,
  type MessageResult,
  type Notice,
  type OwnMessage,
  type QueueRow,
  type QueueView,
} from './input';

const NOW = 1000;
const change = (input: Input, ...events: readonly InputEvent[]) =>
  events.reduce((state, event) => changeInput(state, event, NOW), input);

const hello: Omit<OwnMessage, 'delivery'> = {
  id: 'key-1',
  text: 'Hello',
  request: { kind: 'message' },
  from: { signIn: 'sign-in-1', after: 10 },
};
const sent = { phase: 'accepted', commandId: 'cmd-1' } as const;
const expired = { phase: 'ended', commandId: 'cmd-1', outcome: 'expired' } as const;
const lost = { phase: 'ended', commandId: 'cmd-1', outcome: 'uncertain' } as const;
const unclear = { phase: 'unknown', because: 'signed-in-again' } as const;
const phases = {
  sending: { ...hello, delivery: { phase: 'sending' } },
  checking: { ...hello, delivery: { phase: 'checking' } },
  'checking by itself': { ...hello, delivery: { phase: 'checking', automatic: true } },
  unconfirmed: { ...hello, delivery: { phase: 'unconfirmed' } },
  unknown: { ...hello, delivery: unclear },
  'unknown, in the box': { ...hello, delivery: unclear },
  refused: { ...hello, delivery: { phase: 'refused' } },
  'refused, in the box': { ...hello, delivery: { phase: 'refused' } },
  accepted: { ...hello, delivery: sent },
  'in review': { ...hello, delivery: { ...sent, notice: 'review' } },
  'in review, unread': { ...hello, delivery: { ...sent, notice: 'review', unread: true } },
  'status unread': { ...hello, delivery: { ...sent, notice: 'unknown' } },
  // The conversation has the text now, and the record does not keep a copy of it before the end.
  started: { ...hello, text: '', delivery: { ...sent, started: true } },
  'started, in review': {
    ...hello,
    text: '',
    delivery: { ...sent, notice: 'review', started: true },
  },
  'started, in review, unread': {
    ...hello,
    text: '',
    delivery: { ...sent, notice: 'review', started: true, unread: true },
  },
  ended: { ...hello, delivery: expired },
  'ended, in the box': { ...hello, delivery: expired },
  lost: { ...hello, delivery: lost },
  'lost, in the box': { ...hello, delivery: lost },
  // After a page load, the conversation can come later than the status.
  'lost, without its text': { ...hello, text: '', delivery: lost },
} as const satisfies Record<string, OwnMessage>;
type Phase = keyof typeof phases;
const allPhases = Object.keys(phases) as Phase[];
const having = (...messages: readonly InputMessage[]): Input => ({ ...noInput, messages });
const boxed = (phase: Phase) => (phase.endsWith('in the box') ? 'key-1' : undefined);
const inPhase = (phase: Phase): Input => ({ ...having(phases[phase]), inBox: boxed(phase) });

const answered = (result: MessageResult, id = 'key-1'): InputEvent => ({
  type: 'answered',
  id,
  result,
});
const answeredByItself = (result: MessageResult): InputEvent => ({
  type: 'answered',
  id: 'key-1',
  result,
  byItself: true,
});
const shown = (sequence: number, text: string, commandId?: string): InputEvent => ({
  type: 'conversation',
  messages: [{ sequence, text, commandId }],
});
const accepted = (to: 'gone') => ({
  accepted: to,
  started: to,
  'in review': to,
  'started, in review': to,
  'in review, unread': to,
  'started, in review, unread': to,
  'status unread': to,
});
const fromRequest = <T>(to: T) => ({ sending: to, checking: to, 'checking by itself': to });

/** The phase after the event. A phase that is not listed stays exactly as it is. */
const table: Record<string, { event: InputEvent; to: Partial<Record<Phase, Phase | 'gone'>> }> = {
  'a person asks': {
    event: { type: 'asked', id: 'key-1' },
    to: { unconfirmed: 'checking' },
  },
  'the page asks right after a request without an answer': {
    event: { type: 'asked', id: 'key-1', automatic: true },
    to: { unconfirmed: 'checking by itself' },
  },
  'the same request goes out again': {
    event: { type: 'repeated', id: 'key-1' },
    to: { checking: 'sending' },
  },
  accepted: {
    event: answered({ state: 'accepted', commandId: 'cmd-1' }),
    to: {
      ...fromRequest('accepted'),
      unconfirmed: 'accepted',
      unknown: 'accepted',
      'unknown, in the box': 'accepted',
      refused: 'accepted',
      'refused, in the box': 'accepted',
    },
  },
  'accepted without a name for its command': {
    event: answered({ state: 'accepted' }),
    to: {
      ...fromRequest('gone'),
      unconfirmed: 'gone',
      unknown: 'gone',
      'unknown, in the box': 'gone',
      refused: 'gone',
      'refused, in the box': 'gone',
    },
  },
  'the page finds out by itself that it was accepted': {
    event: answeredByItself({ state: 'accepted', commandId: 'cmd-1' }),
    to: {
      ...fromRequest('accepted'),
      unconfirmed: 'accepted',
      unknown: 'accepted',
      'unknown, in the box': 'accepted',
      refused: 'accepted',
      'refused, in the box': 'accepted',
    },
  },
  'the page finds out by itself that nobody can tell': {
    event: answeredByItself({ state: 'unknown', because: 'signed-in-again' }),
    to: { unconfirmed: 'unknown' },
  },
  // Nobody has pressed, so that takes nothing from a press that has begun since.
  'the page asks by itself and finds nothing out': {
    event: answeredByItself({ state: 'unconfirmed' }),
    to: {},
  },
  'no answer': { event: answered({ state: 'unconfirmed' }), to: fromRequest('unconfirmed') },
  'nobody can tell': {
    event: answered({ state: 'unknown', because: 'signed-in-again' }),
    to: fromRequest('unknown'),
  },
  refused: { event: answered({ state: 'refused' }), to: fromRequest('refused') },
  'the text goes back into the box': {
    event: { type: 'returned', id: 'key-1' },
    to: {
      refused: 'refused, in the box',
      unknown: 'unknown, in the box',
      ended: 'ended, in the box',
    },
  },
  'the person empties the box': {
    event: { type: 'emptied' },
    to: {
      'refused, in the box': 'refused',
      'unknown, in the box': 'unknown',
      'ended, in the box': 'ended',
      'lost, in the box': 'lost',
    },
  },
  dismissed: {
    event: { type: 'discarded', id: 'key-1' },
    to: {
      unconfirmed: 'gone',
      unknown: 'gone',
      'unknown, in the box': 'gone',
      refused: 'gone',
      'refused, in the box': 'gone',
      ended: 'gone',
      'ended, in the box': 'gone',
      lost: 'gone',
      'lost, in the box': 'gone',
      'lost, without its text': 'gone',
      'in review': 'gone',
      'started, in review': 'gone',
      'in review, unread': 'gone',
      'started, in review, unread': 'gone',
      'status unread': 'gone',
    },
  },
  'the conversation shows its command': {
    event: shown(11, 'Hello', 'cmd-1'),
    to: {
      accepted: 'started',
      'in review': 'started, in review',
      'in review, unread': 'started, in review',
      'status unread': 'started',
      ended: 'gone',
      'ended, in the box': 'gone',
      'lost, without its text': 'lost',
    },
  },
  'the conversation shows the same text of another command': {
    event: shown(11, 'Hello', 'cmd-9'),
    to: {},
  },
  // What the conversation shows is stronger, except that nobody knows what a lost run did.
  'it ends without running': {
    event: { type: 'ended', commandId: 'cmd-1', outcome: 'expired' },
    to: {
      accepted: 'ended',
      'in review': 'ended',
      'in review, unread': 'ended',
      'status unread': 'ended',
      started: 'gone',
      'started, in review': 'gone',
      'started, in review, unread': 'gone',
    },
  },
  'its run is lost': {
    event: { type: 'ended', commandId: 'cmd-1', outcome: 'uncertain' },
    to: {
      accepted: 'lost',
      'in review': 'lost',
      'in review, unread': 'lost',
      'status unread': 'lost',
      started: 'lost, without its text',
      'started, in review': 'lost, without its text',
      'started, in review, unread': 'lost, without its text',
    },
  },
  // A question without an answer takes back nothing that is known.
  'its status cannot be read': {
    event: { type: 'observed', commandId: 'cmd-1', notice: 'unknown' },
    to: {
      accepted: 'status unread',
      'in review': 'in review, unread',
      'started, in review': 'started, in review, unread',
    },
  },
  'its status says nothing special': {
    event: { type: 'observed', commandId: 'cmd-1' },
    to: {
      'in review': 'accepted',
      'started, in review': 'started',
      'in review, unread': 'accepted',
      'started, in review, unread': 'started',
      'status unread': 'accepted',
    },
  },
  'it has run': {
    event: { type: 'ended', commandId: 'cmd-1', outcome: 'ran' },
    to: accepted('gone'),
  },
  // The conversation has all that can still be said about a message that has started.
  'the server does not know its command any more': {
    event: { type: 'ended', commandId: 'cmd-1', outcome: 'missing' },
    to: {
      accepted: 'lost',
      'in review': 'lost',
      'in review, unread': 'lost',
      'status unread': 'lost',
      started: 'gone',
      'started, in review': 'gone',
      'started, in review, unread': 'gone',
    },
  },
  'access is being checked': {
    event: { type: 'availability', blocked: 'checking-access' },
    to: {},
  },
};

describe('every phase and every event', () => {
  for (const [name, { event, to }] of Object.entries(table))
    it.each(allPhases)(`${name}: %s`, (phase) => {
      const before = inPhase(phase);
      const after = change(before, event);
      const next = to[phase] ?? phase;
      expect(after.messages).toEqual(next === 'gone' ? [] : [phases[next]]);
      expect(after.inBox).toBe(next === 'gone' ? undefined : boxed(next));
      if (next === phase) expect(after.messages[0]).toBe(before.messages[0]);
      if (next === phase && 'id' in event) expect(after).toBe(before);
    });

  it('goes on under its next key only while the press is on its way', () => {
    const request = { kind: 'message', afterTurn: 3 } as const;
    for (const phase of allPhases) {
      const before = inPhase(phase);
      const after = change(before, { type: 'rekeyed', id: 'key-1', request });
      if (phase === 'sending')
        expect(after.messages).toEqual([{ ...phases.sending, id: nextKey('key-1'), request }]);
      else expect(after).toBe(before);
    }
    expect(nextKey('key-1')).toBe(nextKey('key-1'));
    expect(nextKey('key-1')).not.toBe('key-1');
  });

  it('knows which commands it is not, also if a person has asked again since', () => {
    const event = answeredByItself({ state: 'unconfirmed', others: ['cmd-9'] });
    for (const phase of ['sending', 'checking', 'unconfirmed', 'unknown'] as const)
      expect(change(inPhase(phase), event).messages).toEqual([
        { ...phases[phase], others: ['cmd-9'] },
      ]);
  });

  it('keeps the reason of the last answer while the page asks by itself and learns nothing', () => {
    const reason = 'CMA did not answer.';
    const before = having({ ...phases.unconfirmed, delivery: { phase: 'unconfirmed', reason } });
    const after = change(
      before,
      { type: 'asked', id: 'key-1', automatic: true },
      answered({ state: 'unconfirmed' }),
    );
    expect(after.messages).toEqual(before.messages);
  });

  it('takes a reason that the page found out by itself only while nobody has asked since', () => {
    const reason = 'CMA has this message.';
    const answer = answeredByItself({ state: 'unconfirmed', reason });
    const [open, pressed] = [having(phases.unconfirmed), having(phases.checking)];
    expect(change(open, answer).messages[0]?.delivery).toEqual({ phase: 'unconfirmed', reason });
    expect(change(change(open, answer), answeredByItself({ state: 'unconfirmed' }))).toEqual(
      change(open, answer),
    );
    expect(change(pressed, answer)).toBe(pressed);
  });
});

const press = (id: string, text: string, box = true): InputEvent => ({
  type: 'pressed',
  id,
  text,
  box,
  request: { kind: 'message' },
  from: { signIn: 'sign-in-1', after: 10 },
});

describe('sending another message', () => {
  it.each(allPhases)('while one is %s', (phase) => {
    const before = inPhase(phase);
    const after = change(before, press('key-2', 'Second'));
    const busy = phase === 'sending' || phase === 'checking';
    expect(composer(before, NOW).canSend).toBe(!busy);
    if (busy) expect(after).toBe(before);
    else
      expect(after.messages.map(({ id }) => id)).toEqual(
        // The text of the box takes the place of the message it came from.
        phase.endsWith('in the box') ? ['key-2'] : ['key-1', 'key-2'],
      );
  });

  it('keeps a returned text when a suggested answer is sent instead', () => {
    const after = change(inPhase('refused, in the box'), press('key-2', 'Yes', false));
    expect([after.messages.map(({ id }) => id), after.inBox]).toEqual([
      ['key-1', 'key-2'],
      'key-1',
    ]);
  });

  it('never takes a key twice', () => {
    const before = having(phases.accepted);
    expect(change(before, press('key-1', 'Again'))).toBe(before);
  });

  it('waits for a time only if the server named one, whatever kind of message it was', () => {
    for (const request of [
      { kind: 'message' },
      { kind: 'interrupt', responseId: 'resp-1', turn: 1, revision: 2 },
    ] as const) {
      const sent = having({ ...phases.sending, request });
      const free = change(sent, answered({ state: 'unconfirmed' }));
      expect(composer(free, NOW)).toEqual({ canSend: true });
      const held = change(sent, answered({ state: 'unconfirmed', retryAt: NOW + 40 }));
      expect(composer(held, NOW + 39)).toMatchObject({ because: 'wait', retryAt: NOW + 40 });
      expect(composer(held, NOW + 39).text).toMatch(/^Try again after /);
      expect(change(held, { type: 'asked', id: 'key-1' })).toBe(held);
      expect(composer(held, NOW + 40)).toEqual({ canSend: true });
      const reloaded = restoredInput(savedInput(held));
      expect(composer(reloaded, NOW + 39)).toEqual(composer(held, NOW + 39));
      const next = changeInput(held, press('key-2', 'Second'), NOW + 40);
      expect(next.retryAt).toBeUndefined();
    }
  });

  it('waits for the later of two times that the server named', () => {
    const second = { ...phases.sending, id: 'key-2' };
    const refusedUntil = (id: string, retryAt: number) =>
      ({ type: 'answered', id, result: { state: 'refused', retryAt } }) as const;
    for (const times of [
      [40, 20],
      [20, 40],
    ] as const) {
      const [first, last] = times;
      const input = change(
        having(phases.sending, second),
        refusedUntil('key-1', NOW + first),
        refusedUntil('key-2', NOW + last),
      );
      expect(composer(input, NOW + 39).canSend).toBe(false);
      expect(composer(input, NOW + 40).canSend).toBe(true);
    }
  });
});

describe('sending the same request again', () => {
  const asked = having(phases.checking);
  const seen = (...events: readonly InputEvent[]) =>
    repeatable(change(asked, ...events), 'key-1', 'sign-in-1', NOW);

  it('needs the sign-in and the conversation of the press', () => {
    expect(seen()).toBe(true);
    expect(seen(shown(10, 'Earlier', 'cmd-0'))).toBe(true);
    expect(repeatable(asked, 'key-1', 'sign-in-2', NOW)).toBe('signed-in-again');
    const older = having({ ...phases.checking, from: undefined });
    expect(repeatable(older, 'key-1', 'sign-in-1', NOW)).toBe('not-recorded');
  });

  it('stops at any later message that this tab cannot attribute', () => {
    expect(seen(shown(11, 'Hello', 'cmd-9'))).toBe('moved-on');
    expect(seen(shown(11, 'Edited elsewhere', 'cmd-9'))).toBe('moved-on');
    expect(seen(shown(11, 'Something without a command'))).toBe('moved-on');
  });

  it('is not stopped by an equal text that waits, because the server admits a key only once', () => {
    expect(seen(listed(row('cmd-9', 'Hello')))).toBe(true);
  });

  it('is not stopped by the other messages of this tab', () => {
    const later = { ...phases.accepted, id: 'key-2', text: 'Second' };
    const both = having(phases.unconfirmed, later);
    const state = change(both, shown(11, 'Second', 'cmd-1'), { type: 'asked', id: 'key-1' });
    expect(repeatable(state, 'key-1', 'sign-in-1', NOW)).toBe(true);
    // Also not once they have run, and however many ran since then.
    const over = Array.from({ length: 5 }, (_, index) => `cmd-${String(index + 1)}`);
    const many = having(
      phases.checking,
      ...over.map((commandId): InputMessage => {
        return { ...later, id: `key-${commandId}`, delivery: { phase: 'accepted', commandId } };
      }),
    );
    const ran = change(
      many,
      {
        type: 'conversation',
        messages: over.map((commandId, index) => ({ sequence: 11 + index, text: 'S', commandId })),
      },
      ...over.map((commandId): InputEvent => ({ type: 'ended', commandId, outcome: 'ran' })),
    );
    expect(ran.messages).toEqual([phases.checking]);
    expect(repeatable(ran, 'key-1', 'sign-in-1', NOW)).toBe(true);
  });

  it('is stopped by a message from elsewhere, also once that one has run', () => {
    const events: InputEvent[] = [
      listed(row('cmd-9', 'Hello')),
      shown(11, 'Hello', 'cmd-9'),
      { type: 'ended', commandId: 'cmd-9', outcome: 'ran' },
    ];
    expect(seen(...events)).toBe('moved-on');
    // Unless the answer says that it was this message all along.
    const both = having(phases.unconfirmed, { ...phases.checking, id: 'key-2' });
    const known = change(both, ...events, answered({ state: 'accepted', commandId: 'cmd-9' }));
    expect(known.messages.map(({ id }) => id)).toEqual(['key-2']);
    expect(repeatable(known, 'key-2', 'sign-in-1', NOW)).toBe(true);
  });

  it('needs neither while the server keeps the key for the person', () => {
    const from = { ...phases.checking.from!, keptUntil: NOW + 10 };
    const state = change(having({ ...phases.checking, from }), shown(11, 'From somebody else'));
    expect(repeatable(state, 'key-1', 'sign-in-2', NOW + 9)).toBe(true);
    expect(repeatable(state, 'key-1', 'sign-in-2', NOW + 10)).toBe('signed-in-again');
    expect(repeatable(state, 'key-1', 'sign-in-1', NOW + 10)).toBe('moved-on');
  });
});

describe('a message whose command is not known', () => {
  const unconfirmed = having(phases.unconfirmed);
  const asks = (before: Input, event: InputEvent) => perhapsShown(before, change(before, event));

  it('is worth a question when its text comes into the conversation', () => {
    expect(asks(unconfirmed, shown(11, 'Hello', 'cmd-9'))).toEqual(['key-1']);
    expect(asks(unconfirmed, shown(11, 'Other', 'cmd-9'))).toEqual([]);
    // Asked once. The same row again is no news.
    expect(
      asks(change(unconfirmed, shown(11, 'Hello', 'cmd-9')), shown(11, 'Hello', 'cmd-9')),
    ).toEqual([]);
    for (const phase of allPhases)
      if (phase !== 'unconfirmed')
        expect(asks(inPhase(phase), shown(11, 'Hello', 'cmd-9'))).toEqual([]);
  });

  it('is not the message of this tab that just started with the same text', () => {
    const both = having(phases.unconfirmed, { ...phases.accepted, id: 'key-2' });
    expect(asks(both, shown(11, 'Hello', 'cmd-1'))).toEqual([]);
  });

  const interruption: OwnMessage = {
    ...phases.unconfirmed,
    request: { kind: 'interrupt', responseId: 'resp-1', turn: 9, revision: 2 },
  };
  it.each([
    [
      'the next message',
      [shown(11, 'Hello', 'cmd-9')],
      [{ ...interruption, text: '', delivery: { ...sent, commandId: 'cmd-9', started: true } }],
    ],
    ['the next message, if nobody names its command', [shown(11, 'Hello')], [interruption]],
    ['an earlier message', [shown(10, 'Hello', 'cmd-9')], [interruption]],
    ['another text', [shown(11, 'Other', 'cmd-9')], [interruption]],
    [
      'a later message after another one',
      [
        {
          type: 'conversation',
          messages: [
            { sequence: 11, text: 'Other', commandId: 'cmd-8' },
            { sequence: 14, text: 'Hello', commandId: 'cmd-9' },
          ],
        },
      ],
      [interruption],
    ],
  ] as const)('that interrupts is settled by the next message only: %s', (_, events, left) => {
    expect(change(having(interruption), ...events).messages).toEqual(left);
  });

  it('that interrupts is not a message of this tab with the same text that was dismissed', () => {
    const dismissed = change(having(phases['status unread'], { ...interruption, id: 'key-2' }), {
      type: 'discarded',
      id: 'key-1',
    });
    // The list can name it once more before it starts. It is still one of this tab.
    for (const events of [[], [listed(row('cmd-1', 'Hello'))]]) {
      const after = change(dismissed, ...events, shown(11, 'Hello', 'cmd-1'), ends('ran'));
      expect(after.messages).toEqual([{ ...interruption, id: 'key-2' }]);
    }
  });

  const unanswered: readonly InputEvent[] = [
    { ...interruption, from: hello.from!, type: 'pressed', box: true },
    answered({ state: 'unconfirmed' }),
  ];
  const waits = listed(row('cmd-9', 'Hello'));
  const starts = shown(11, 'Hello', 'cmd-9');
  const ran: InputEvent = { type: 'ended', commandId: 'cmd-9', outcome: 'ran' };
  it.each([
    ['waited', [waits]],
    // Its status can be there before the conversation shows it.
    ['had run', [waits, ran]],
  ] as const)('that interrupts is not one from elsewhere that %s before', (_, before) => {
    const pressed = change(noInput, ...before, ...unanswered);
    for (const page of [pressed, restoredInput(savedInput(pressed))])
      for (const events of [[starts], [starts, ran], [ran, starts]])
        expect(change(page, ...events).messages).toContainEqual({
          ...interruption,
          others: ['cmd-9'],
        });
  });

  it.each([
    ['that interrupts', interruption],
    ['that waits', hello],
  ])('%s keeps what it is not only until it has its answer', (_, sent) => {
    const pressed = change(noInput, waits, {
      ...sent,
      from: hello.from!,
      type: 'pressed',
      box: true,
    });
    const others = (event?: InputEvent) => {
      const [, message] = change(pressed, ...(event ? [event] : [])).messages;
      return (message as OwnMessage).others;
    };
    expect(others()).toEqual(['cmd-9']);
    expect(others(answered({ state: 'unconfirmed' }))).toEqual(['cmd-9']);
    expect(others(answered({ state: 'accepted', commandId: 'cmd-1' }))).toBeUndefined();
    expect(others(answered({ state: 'refused' }))).toBeUndefined();
    expect(others({ type: 'rekeyed', id: 'key-1', request: { kind: 'message' } })).toEqual([
      'cmd-9',
    ]);
  });

  it('that interrupts is taken for one from elsewhere that is known only since then', () => {
    expect(change(noInput, ...unanswered, waits, starts).messages).toMatchObject([
      { id: 'key-1', delivery: { commandId: 'cmd-9', started: true } },
    ]);
  });

  /** Two equal messages of this tab, and no answer to either of them. */
  const twice = having(phases.unconfirmed, { ...interruption, id: 'key-2' });
  it('that interrupts leaves its text to another message from here, as long as that can have it', () => {
    const both = change(twice, starts);
    expect(both.messages).toEqual(twice.messages);
    expect(perhapsShown(twice, both)).toContain('key-1');
    // The server knows the other one, so the interruption is still without an answer.
    const asked = change(both, { type: 'asked', id: 'key-1', automatic: true });
    const known = change(asked, answered({ state: 'accepted', commandId: 'cmd-9' }));
    expect(known.messages).toMatchObject([
      { id: 'key-1', delivery: { commandId: 'cmd-9', started: true } },
      { id: 'key-2', text: 'Hello', delivery: { phase: 'unconfirmed' } },
    ]);
  });

  it('that interrupts has its text as soon as the other message cannot have it', () => {
    const started = { id: 'key-2', delivery: { commandId: 'cmd-9', started: true } };
    // The server knows the other one under another command, so each has its own.
    const known = change(twice, starts, answered({ state: 'accepted', commandId: 'cmd-8' }));
    expect(known.messages).toMatchObject([
      { id: 'key-1', delivery: { commandId: 'cmd-8' } },
      started,
    ]);
    // What the server has said about that command before stays with it.
    const review = { type: 'observed', commandId: 'cmd-9', notice: 'review' } as const;
    const reviewed = change(
      twice,
      review,
      starts,
      answered({ state: 'accepted', commandId: 'cmd-8' }),
    );
    expect(reviewed.messages).toMatchObject([
      { id: 'key-1' },
      { ...started, delivery: { ...started.delivery, notice: 'review' } },
    ]);
    const apart = having(
      { ...phases.unconfirmed, others: ['cmd-9'] },
      { ...interruption, id: 'key-2' },
    );
    expect(change(apart, starts).messages).toMatchObject([{ id: 'key-1' }, started]);
    // The other one was pressed after this text was there.
    const later = having(
      { ...phases.unconfirmed, from: { ...hello.from!, after: 11 } },
      { ...interruption, id: 'key-2' },
    );
    expect(change(later, starts).messages).toMatchObject([{ id: 'key-1' }, started]);
  });

  const discard = { type: 'discarded', id: 'key-1' } as const;
  it.each([
    ['another message, whose text is there', twice, [starts, discard]],
    ['another message, whose text comes later', twice, [discard, starts]],
    [
      'an equal interruption',
      having(interruption, { ...interruption, id: 'key-2' }),
      [discard, starts],
    ],
  ])('that interrupts stays when the person puts away %s', (_, both, events) => {
    const after = change(both, ...events);
    for (const page of [after, change(restoredInput(savedInput(after)), starts)]) {
      expect(page.messages).toMatchObject([{ id: 'key-2', delivery: { phase: 'unconfirmed' } }]);
      expect(messageView(page, page.messages[0]!, NOW).actions).toMatchObject([
        { type: 'asked', enabled: true },
        { type: 'discarded', enabled: true },
      ]);
    }
    // The answer to its own request ends the doubt.
    const asked = change(after, { type: 'asked', id: 'key-2' }, { type: 'repeated', id: 'key-2' });
    const result = { state: 'accepted', commandId: 'cmd-9' } as const;
    const [known] = change(asked, { type: 'answered', id: 'key-2', result }).messages;
    expect(known).toMatchObject({ delivery: { commandId: 'cmd-9', started: true } });
    expect(known).not.toHaveProperty('doubled');
  });

  const pressAgain = (text = 'Hello'): readonly InputEvent[] => [
    { ...interruption, id: 'key-2', text, from: hello.from!, type: 'pressed', box: true },
    answered({ state: 'unconfirmed' }, 'key-2'),
  ];
  it.each([
    ['another message', unconfirmed, [discard]],
    ['an equal interruption', having(interruption), [discard]],
    ['another message by sending it anew from the message box', inPhase('unknown, in the box'), []],
  ] as const)('that interrupts stays if the person had put away %s before', (_, before, events) => {
    const away = change(before, ...events);
    for (const page of [away, restoredInput(savedInput(away))]) {
      const pressed = change(page, ...pressAgain());
      for (const again of [pressed, restoredInput(savedInput(pressed))])
        expect(change(again, starts).messages).toMatchObject([
          { id: 'key-2', text: 'Hello', delivery: { phase: 'unconfirmed' } },
        ]);
      // Another text is no reason to doubt.
      const other = change(page, ...pressAgain('Other'), shown(11, 'Other', 'cmd-9'));
      expect(other.messages).toMatchObject([{ id: 'key-2', delivery: { started: true } }]);
    }
  });

  it('is kept by the beginning of its text only, once, and among the last 200', () => {
    const text = 'Hello '.repeat(1000);
    const long = having({ ...interruption, text }, { ...interruption, id: 'key-3', text });
    const away = change(long, discard, { type: 'discarded', id: 'key-3' });
    expect(away.settled).toEqual([{ own: true, hidden: 'for-good', text: text.slice(0, 200) }]);
    const [message] = change(away, ...pressAgain(text), shown(11, text, 'cmd-9')).messages;
    expect(message).toMatchObject({ id: 'key-2', delivery: { phase: 'unconfirmed' } });
    const texts = Array.from({ length: 201 }, (_, index) => `Text ${String(index)}`);
    const many = texts.reduce(
      (page, next) => change({ ...page, messages: [{ ...interruption, text: next }] }, discard),
      noInput,
    );
    expect(many.settled.map((row) => row.text)).toEqual(texts.slice(1));
  });

  it('can be tried again and dismissed if neither of two equal ones ever gets an answer', () => {
    const both = change(twice, starts);
    for (const message of both.messages)
      expect(messageView(both, message, NOW)).toMatchObject({
        status: 'Awaiting confirmation',
        actions: [
          { type: 'asked', enabled: true },
          { type: 'discarded', enabled: true },
        ],
      });
  });

  it.each([
    ['is lost', { state: 'unconfirmed' }, { phase: 'unconfirmed' }, true],
    [
      'comes',
      { state: 'accepted', commandId: 'cmd-9' },
      { commandId: 'cmd-9', started: true },
      undefined,
    ],
  ] as const)(
    'that interrupts is still on its way when the person puts away an equal one, and its answer %s',
    (_, result, delivery, doubled) => {
      const sending = { ...interruption, id: 'key-2', delivery: { phase: 'sending' } } as const;
      const both = having(phases.unconfirmed, sending);
      const answer = { type: 'answered', id: 'key-2', result } as const;
      for (const events of [
        [discard, answer, starts],
        [discard, starts, answer],
        [starts, discard, answer],
      ]) {
        const [left, ...others] = change(both, ...events).messages;
        expect(others).toEqual([]);
        expect(left).toMatchObject({ id: 'key-2', delivery });
        expect((left as OwnMessage).doubled).toBe(doubled);
      }
    },
  );

  it('that interrupts is one of two equal ones, so both stay until one has its answer', () => {
    const twins = change(having(interruption, { ...interruption, id: 'key-2' }), starts);
    expect(twins.messages).toMatchObject([
      { id: 'key-1', delivery: { phase: 'unconfirmed' } },
      { id: 'key-2', delivery: { phase: 'unconfirmed' } },
    ]);
    const asked = change(twins, { type: 'asked', id: 'key-2' }, { type: 'repeated', id: 'key-2' });
    const result = { state: 'accepted', commandId: 'cmd-9' } as const;
    // The text belongs to the one that the server has named, and the other one never arrived.
    expect(change(asked, { type: 'answered', id: 'key-2', result }).messages).toMatchObject([
      { id: 'key-1', text: 'Hello', delivery: { phase: 'unconfirmed' } },
      { id: 'key-2', delivery: { commandId: 'cmd-9', started: true } },
    ]);
  });

  it.each([
    ['refused', { state: 'refused', retryAt: NOW + 40 }],
    ['unconfirmed', { state: 'unconfirmed', retryAt: NOW + 40 }],
    ['unknown', { state: 'unknown', because: 'moved-on', retryAt: NOW + 40 }],
  ] as const)('leaves a time that the server named when it is %s', (_, result) => {
    const waits = change({ ...inPhase('sending'), retryAt: NOW + 10 }, answered(result));
    expect(waits.retryAt).toBe(NOW + 40);
    // An earlier one of another answer does not shorten it.
    const longer = change({ ...inPhase('sending'), retryAt: NOW + 90 }, answered(result));
    expect(longer.retryAt).toBe(NOW + 90);
  });
});

function row(commandId: string, text: string, revision = 1): QueueRow {
  return { commandId, responseId: 'resp-1', text, revision };
}
function listed(...rows: readonly QueueRow[]): InputEvent {
  return { type: 'queue', rows };
}
/** What stands on the screen, and nothing else of the state. */
const screen = (input: Input, queue?: QueueView) => {
  const { waiting, others } = onScreen(input, queue);
  return [
    ...waiting.map(({ text, waiting: { revision } }) => `queued: ${text} (${String(revision)})`),
    ...others.map((message) => `${messageView(input, message, NOW).status}: ${message.text}`),
    ...input.changes.map(({ text, phase }) => `${text ? `edit “${text}”` : 'removal'}: ${phase}`),
  ];
};

describe('the messages that wait', () => {
  const own = having(phases.accepted);

  it('stand in the conversation as soon as nothing but their turn is missing', () => {
    const later = change(
      own,
      press('key-2', 'Later'),
      { type: 'answered', id: 'key-2', result: { state: 'accepted', commandId: 'cmd-2' } },
      listed(row('cmd-1', 'Hello'), row('cmd-2', 'Later')),
    );
    const places = (input: Input) => {
      const { waiting, others } = onScreen(input, { startsNext: true });
      return {
        waiting: waiting.map(({ text }) => text),
        others: others.map(
          (message) => `${messageView(input, message, NOW).status}: ${message.text}`,
        ),
      };
    };
    expect(places(later)).toEqual({ waiting: ['Later'], others: ['Sent: Hello'] });
    expect(places(restoredInput(savedInput(later)))).toEqual(places(later));
    // Another tab has sent the first one, and this one has to wait for it.
    const behind = change(own, listed(row('cmd-9', 'From another tab'), row('cmd-1', 'Hello')));
    expect(places(behind)).toEqual({ waiting: ['From another tab', 'Hello'], others: [] });
    // Its row says what became of the edit.
    const changed = change(later, {
      type: 'changed',
      key: 'change',
      commandId: 'cmd-1',
      text: 'New',
    });
    expect(places(changed)).toEqual({ waiting: ['Hello', 'Later'], others: [] });
  });

  it('stand in the list from their acceptance on, until something says that they run', () => {
    const queued = (input: Input) => screen(input, { list: true });
    const later = [
      press('key-2', 'Later'),
      { type: 'answered', id: 'key-2', result: { state: 'accepted', commandId: 'cmd-2' } },
    ] as const;
    const both = change(own, listed(row('cmd-1', 'Hello')), ...later);
    expect(queued(both)).toEqual(['queued: Hello (1)', 'queued: Later (0)']);
    expect(onScreen(both, { list: true }).waiting.map(({ waiting }) => waiting.locked)).toEqual([
      undefined,
      true,
    ]);
    // Without its revision nobody can change it.
    const edit = { type: 'changed', key: 'edit-1', commandId: 'cmd-2', text: 'Better' } as const;
    expect(change(both, edit)).toBe(both);
    // A status that cannot be read either is no news, and a reload changes nothing.
    const unread = change(both, observed('unknown', 'cmd-2'));
    expect(queued(unread)).toEqual(queued(both));
    expect(queued(restoredInput(savedInput(unread)))).toEqual(queued(both));
    expect(queued(change(unread, shown(11, 'Later', 'cmd-2')))).toEqual(['queued: Hello (1)']);
    // Then nobody knows either whether it is the next one to run.
    const next = (input: Input) => screen(input, { list: true, startsNext: true });
    expect(next(own)).toEqual(['Sent: Hello']);
    expect(next(change(own, observed('unknown')))).toEqual(['queued: Hello (0)']);
    expect(queued(change(both, listed(row('cmd-1', 'Hello'))))).toEqual([
      'queued: Hello (1)',
      'Sent: Later',
    ]);
    // A page without a list has no place for them.
    expect(screen(both)).toEqual(['queued: Hello (1)', 'Sent: Later']);
  });

  it('are in no list if they come into the reply that runs, or take its place', () => {
    const response = { responseId: 'resp-1', turn: 3, revision: 7 } as const;
    for (const request of [
      { kind: 'steer', ...response },
      { kind: 'interrupt', ...response },
    ] as const)
      expect(screen(change(having({ ...phases.accepted, request })), { list: true })).toEqual([
        'Sent: Hello',
      ]);
  });

  it('keep their place while an edit or a removal is open, also after they left the list', () => {
    const both = change(own, listed(row('cmd-1', 'Hello'), row('cmd-9', 'From another tab')));
    const edit = { type: 'changed', key: 'edit-1', commandId: 'cmd-9', text: 'Better' } as const;
    const left = change(both, edit, listed(row('cmd-1', 'Hello')));
    expect(screen(left)).toEqual([
      'queued: From another tab (1)',
      'queued: Hello (1)',
      'edit “Better”: sending',
    ]);
    expect(change(left, { ...edit, key: 'edit-2' })).toBe(left);
    for (const notice of ['review', 'uncertain'] as const) {
      const [first] = onScreen(change(left, observed(notice, 'cmd-9'))).waiting;
      expect(first).toMatchObject({ id: 'cmd-9', delivery: { notice } });
    }
    // The server names the command no more, so nobody can tell what became of it.
    const lost = change(left, ends('missing', 'cmd-9'));
    expect(screen(lost)).toEqual([
      'queued: Hello (1)',
      'We can’t tell what the Agent did with this message. Check the conversation before you send it again.: From another tab',
      'edit “Better”: sending',
    ]);
    const lateAnswer = { state: 'unconfirmed' } as const;
    expect(
      change(lost, { type: 'change-answered', key: 'edit-1', result: lateAnswer }).changes,
    ).toMatchObject([{ phase: 'unknown' }]);
  });

  it('are there once each, in the order of the server', () => {
    const input = change(own, listed(row('cmd-9', 'From another tab'), row('cmd-1', 'Hello')));
    expect(screen(input)).toEqual(['queued: From another tab (1)', 'queued: Hello (1)']);
    expect(change(input, listed(row('cmd-9', 'From another tab'), row('cmd-1', 'Hello')))).toBe(
      input,
    );
    expect(screen(change(input, listed(row('cmd-1', 'Hello'), row('cmd-9', 'Moved'))))).toEqual([
      'queued: Hello (1)',
      'queued: Moved (1)',
    ]);
    expect(screen(change(input, listed()))).toEqual(['Sent: Hello']);
  });

  it('are not on the screen twice if the list is faster than the answer to the request', () => {
    const before = change(noInput, listed(row('cmd-8', 'Hello')));
    const sending = change(before, press('key-1', 'Hello'));
    const both = change(sending, listed(row('cmd-8', 'Hello'), row('cmd-1', 'Hello')));
    // The one that was there before the press is another message for certain.
    expect(screen(both)).toEqual(['queued: Hello (1)', 'Sending…: Hello']);
    expect(onScreen(both).waiting).toMatchObject([{ id: 'cmd-8' }]);
    const taken = change(both, answered({ state: 'accepted', commandId: 'cmd-1' }));
    expect(screen(taken)).toEqual(['queued: Hello (1)', 'queued: Hello (1)']);
    const lost = change(both, answered({ state: 'unconfirmed' }));
    const checking = change(lost, { type: 'asked', id: 'key-1', automatic: true });
    for (const [state, own] of [
      [lost, 'Awaiting confirmation: Hello'],
      [checking, 'Checking whether your message arrived…: Hello'],
    ] as const) {
      // The rows come in another order after a reload.
      const reloaded = change(restoredInput(savedInput(state)), listed(row('cmd-1', 'Hello')));
      expect(screen(state)).toEqual(['queued: Hello (1)', own]);
      expect(onScreen(state).waiting).toMatchObject([{ id: 'cmd-8' }]);
      expect(screen(reloaded)).toEqual(['Awaiting confirmation: Hello']);
      const again = change(reloaded, listed(row('cmd-8', 'Hello'), row('cmd-1', 'Hello')));
      expect(onScreen(again).waiting).toMatchObject([{ id: 'cmd-8' }]);
    }
    // Asking no longer helps, or the person has put it away. Then the row is all there is to see.
    const unknown = change(both, answered({ state: 'unknown', because: 'signed-in-again' }));
    expect(onScreen(unknown).waiting).toMatchObject([{ id: 'cmd-8' }, { id: 'cmd-1' }]);
    const dismissed = change(lost, { type: 'discarded', id: 'key-1' });
    expect(onScreen(dismissed).waiting).toMatchObject([{ id: 'cmd-8' }, { id: 'cmd-1' }]);
    const other = change(sending, listed(row('cmd-8', 'Hello'), row('cmd-9', 'Something else')));
    expect(screen(other)).toEqual([
      'queued: Hello (1)',
      'queued: Something else (1)',
      'Sending…: Hello',
    ]);
  });

  it('leave a row away for each message without an answer, and none that is being changed', () => {
    const lost = (id: string) => [press(id, 'Hello'), answered({ state: 'unconfirmed' }, id)];
    const rows = listed(row('cmd-1', 'Hello'), row('cmd-2', 'Hello'), row('cmd-3', 'Hello'));
    const twins = change(noInput, ...lost('key-1'), ...lost('key-2'), rows);
    expect(onScreen(twins).waiting).toMatchObject([{ id: 'cmd-3' }]);
    const editing = change(
      noInput,
      listed(row('cmd-9', 'From another tab')),
      { type: 'changed', key: 'edit-1', commandId: 'cmd-9', text: 'Better' },
      press('key-1', 'Hello'),
      listed(row('cmd-9', 'Hello', 2)),
    );
    const older = { ...editing.messages.find(({ id }) => id === 'key-1')!, others: undefined };
    const state = { ...editing, messages: [editing.messages[0]!, older] };
    expect(onScreen(state).waiting).toMatchObject([{ id: 'cmd-9' }]);
  });

  it('come back once the server has them and does not know the message without an answer', () => {
    const lost = change(noInput, press('key-1', 'Hello'), answered({ state: 'unconfirmed' }));
    const both = change(lost, listed(row('cmd-1', 'Hello'), row('cmd-2', 'Hello')));
    expect(onScreen(both).waiting).toMatchObject([{ id: 'cmd-2' }]);
    expect(perhapsListed(both)).toEqual(['key-1']);
    // A question without an answer says nothing.
    const asked = change(both, { type: 'asked', id: 'key-1', automatic: true });
    expect(perhapsListed(asked)).toEqual([]);
    expect(perhapsListed(change(asked, answered({ state: 'unconfirmed' })))).toEqual(['key-1']);

    const others = ['cmd-1', 'cmd-2'];
    const another = change(asked, answered({ state: 'unconfirmed', others }));
    const reloaded = change(
      restoredInput(savedInput(another)),
      listed(row('cmd-1', 'Hello'), row('cmd-2', 'Hello')),
    );
    for (const state of [another, reloaded]) {
      expect(onScreen(state).waiting).toMatchObject([{ id: 'cmd-1' }, { id: 'cmd-2' }]);
      expect(onScreen(state).others).toMatchObject([{ id: 'key-1' }]);
      expect(perhapsListed(state)).toEqual([]);
    }
    // The answer holds for the conversation too, and for no other command.
    const asksAbout = (commandId: string) =>
      perhapsShown(another, change(another, shown(11, 'Hello', commandId)));
    expect(asksAbout('cmd-1')).toEqual([]);
    expect(asksAbout('cmd-3')).toEqual(['key-1']);
    // One that came after the question can still be it.
    const later = change(
      another,
      listed(...others.map((id) => row(id, 'Hello')), row('cmd-3', 'Hello')),
    );
    expect(onScreen(later).waiting).toMatchObject([{ id: 'cmd-1' }, { id: 'cmd-2' }]);
    expect(perhapsListed(later)).toEqual(['key-1']);
  });

  it.each([
    ['steer', false],
    ['interrupt', true],
  ] as const)('of the list and one with the same text that would %s', (kind, leftAway) => {
    const request = { kind, responseId: 'response-1', turn: 7, revision: 2 } as const;
    const lost = having({ ...hello, request, delivery: { phase: 'unconfirmed' } });
    const both = change(lost, listed(row('cmd-1', 'Hello')));
    expect(onScreen(both).waiting).toHaveLength(leftAway ? 0 : 1);
    // Nobody can ask about either of them, so the page does not try.
    expect(perhapsListed(both)).toEqual([]);
  });

  it('come back beside the same text sent anew if the list names one that was put away', () => {
    const away = change(own, observed('unknown'), { type: 'discarded', id: 'key-1' });
    const both = change(away, press('key-2', 'Hello'), listed(row('cmd-1', 'Hello')));
    expect(screen(both)).toEqual(['queued: Hello (1)', 'Sending…: Hello']);
  });

  it('stay in the list behind one that is left away', () => {
    const own = change(
      noInput,
      press('key-1', 'Later'),
      answered({ state: 'accepted', commandId: 'cmd-2' }),
    );
    const both = change(
      own,
      press('key-2', 'Hello'),
      answered({ state: 'unconfirmed' }, 'key-2'),
      listed(row('cmd-1', 'Hello'), row('cmd-2', 'Later')),
    );
    expect(screen(both, { startsNext: true })).toEqual([
      'queued: Later (1)',
      'Awaiting confirmation: Hello',
    ]);
  });

  it('have the text that another tab gave them, also after the end', () => {
    const edited = change(own, listed(row('cmd-1', 'Better', 2)));
    expect(edited.messages).toMatchObject([{ id: 'key-1', text: 'Better' }]);
    expect(screen(change(edited, ends('expired')))).toEqual(['Expired before starting: Better']);
  });

  it('say how they ended, also those from elsewhere and after a reload', () => {
    const both = change(own, listed(row('cmd-1', 'Hello'), row('cmd-9', 'From another tab')));
    const reloaded = restoredInput(savedInput(both));
    expect(screen(reloaded)).toEqual(screen(both));
    const ended = change(
      reloaded,
      listed(),
      { type: 'ended', commandId: 'cmd-1', outcome: 'expired' },
      { type: 'ended', commandId: 'cmd-9', outcome: 'access' },
    );
    expect(screen(ended)).toEqual([
      'Expired before starting: Hello',
      'Message could not continue because access was unavailable. Review access before trying again.: From another tab',
    ]);
    const dismissed = change(ended, { type: 'discarded', id: 'cmd-9' });
    expect(change(dismissed, listed(row('cmd-9', 'From another tab')))).toBe(dismissed);
  });

  it('say that they were removed, unless this tab did it or never sent them', () => {
    const both = change(own, listed(row('cmd-1', 'Hello'), row('cmd-9', 'From another tab')));
    const waits = 'queued: From another tab (1)';
    const removed = change(both, ends('cancelled'));
    expect(screen(removed)).toEqual([waits, 'Removed before it started: Hello']);
    // A list that was read before does not bring it back, nor one from elsewhere.
    const older = listed(row('cmd-1', 'Hello'), row('cmd-9', 'From another tab'));
    expect(screen(change(removed, ends('cancelled', 'cmd-9'), older))).toEqual([
      'Removed before it started: Hello',
    ]);

    const removal = { type: 'changed', key: 'change', commandId: 'cmd-1' } as const;
    const answer = (state: 'unconfirmed' | 'refused') =>
      ({ type: 'change-answered', key: 'change', result: { state } }) as const;
    for (const here of [[removal], [removal, answer('unconfirmed')]])
      expect(screen(change(both, ...here, ends('cancelled')))).toEqual([waits]);
    expect(screen(change(both, removal, answer('refused'), ends('cancelled')))).toEqual([
      waits,
      'Removed before it started: Hello',
    ]);
  });

  it('say so too if the list brought them back after they were dismissed here', () => {
    const dismissed = change(own, observed('unknown'), { type: 'discarded', id: 'key-1' });
    const back = change(dismissed, listed(row('cmd-1', 'Hello')));
    expect(screen(change(back, ends('cancelled')))).toEqual(['Removed before it started: Hello']);
  });

  it('do not come back from a list that was read before they started or ended', () => {
    const both = change(own, listed(row('cmd-1', 'Hello'), row('cmd-9', 'From another tab')));
    for (const [commandId, left] of [
      ['cmd-1', 'queued: From another tab (1)'],
      ['cmd-9', 'queued: Hello (1)'],
    ] as const)
      for (const events of [
        [shown(11, 'Hello', commandId)],
        [shown(11, 'Hello', commandId), ends('ran', commandId)],
        [ends('ran', commandId)],
      ]) {
        const after = change(both, ...events);
        expect(screen(after)).toEqual([left]);
        const older = listed(row('cmd-1', 'Hello'), row('cmd-9', 'From another tab'));
        expect(screen(change(after, older))).toEqual([left]);
      }
  });

  it('still name the command that stops a response after they started', () => {
    const admitted = { state: 'accepted', commandId: 'cmd-1', controlId: 'cmd-2' } as const;
    const started = change(having(phases.sending), answered(admitted), shown(11, 'Hello', 'cmd-1'));
    expect(started.messages).toMatchObject([{ delivery: { started: true, controlId: 'cmd-2' } }]);
  });

  it('are asked about until the server names their end, whatever the conversation shows', () => {
    const started = change(own, shown(11, 'Hello', 'cmd-1'));
    expect(screen(started)).toEqual([]);
    expect(started.messages.map(commandOf)).toEqual(['cmd-1']);
    expect(change(started, ends('ran')).messages).toEqual([]);
  });

  it('that lost their run say so until a person dismisses it', () => {
    const notice =
      'We can’t tell what the Agent did with this message. Check the conversation before you send it again.';
    const start = shown(11, 'Hello', 'cmd-1');
    const shownThenLost = change(own, start, ends('uncertain'));
    expect(screen(shownThenLost)).toEqual([`${notice}: Hello`]);
    // The conversation of a shared Agent never says which command a message is from.
    const reloaded = change(restoredInput(savedInput(shownThenLost)), shown(11, 'Hello'));
    expect(screen(reloaded)).toEqual([`${notice}: Hello`]);
    const [message] = onScreen(reloaded).others;
    // The Agent may have worked on it, so nothing here sends it a second time.
    const labels = messageView(reloaded, message!, NOW).actions.map(({ label }) => label);
    expect(labels).toEqual(['Dismiss']);
    const dismissed = change(shownThenLost, { type: 'discarded', id: 'key-1' });
    expect(screen(dismissed)).toEqual([]);
    expect(change(dismissed, ends('uncertain'))).toBe(dismissed);
  });
});

function ends(
  outcome: Extract<InputEvent, { type: 'ended' }>['outcome'],
  commandId = 'cmd-1',
): InputEvent {
  return { type: 'ended', commandId, outcome };
}

function observed(notice?: Notice, commandId = 'cmd-1'): InputEvent {
  return { type: 'observed', commandId, notice };
}

/** Every order of the same facts. */
const orders = <T>(facts: readonly T[]): T[][] =>
  facts.length < 2
    ? [[...facts]]
    : facts.flatMap((first, index) =>
        orders(facts.filter((_, other) => other !== index)).map((rest) => [first, ...rest]),
      );

describe('facts about one message give one result, whichever comes first', () => {
  const waiting = change(having(phases.accepted), listed(row('cmd-1', 'Hello')));
  const edit = change(waiting, {
    type: 'changed',
    key: 'change',
    commandId: 'cmd-1',
    text: 'Better',
  });
  const removal = change(waiting, { type: 'changed', key: 'change', commandId: 'cmd-1' });
  const answer = (state: 'applied' | 'unconfirmed' | 'refused'): InputEvent => ({
    type: 'change-answered',
    key: 'change',
    result: { state },
  });
  const end = ends('expired');
  const lostRun = ends('uncertain');
  const start = shown(11, 'Hello', 'cmd-1');
  const notice =
    'We can’t tell what the Agent did with this message. Check the conversation before you send it again.: Hello';
  const taken = answered({ state: 'accepted', commandId: 'cmd-1' });
  const older = listed(row('cmd-1', 'Hello'));
  const elsewhere = change(having(phases.sending), older);

  it.each<[string, Input, readonly InputEvent[], readonly string[]]>([
    ['its end and its start', waiting, [end, start], []],
    ['a lost run and its start', waiting, [lostRun, start], [notice]],
    ['the start of one from elsewhere and an earlier list', noInput, [start, older], []],
    ['its answer and its end', elsewhere, [taken, end], ['Expired before starting: Hello']],
    ['its answer and its start', elsewhere, [taken, start], []],
    ['its answer, its start and a lost run', elsewhere, [taken, start, lostRun], [notice]],
    [
      'its answer, its start and an earlier list',
      having(phases.sending),
      [taken, start, older],
      [],
    ],
    [
      'its answer and an edit in another tab',
      having(phases.sending),
      [taken, listed(row('cmd-1', 'Better', 2))],
      ['queued: Better (2)'],
    ],
    [
      'an applied edit and the end',
      edit,
      [answer('applied'), end],
      ['Expired before starting: Better'],
    ],
    ['an applied edit and the start', edit, [answer('applied'), shown(11, 'Better', 'cmd-1')], []],
    [
      'an edit without an answer and the end',
      edit,
      [answer('unconfirmed'), end],
      ['Expired before starting: Hello', 'edit “Better”: unknown'],
    ],
    [
      'an edit without an answer and the list that has it',
      edit,
      [answer('unconfirmed'), listed(row('cmd-1', 'Better', 2))],
      ['queued: Better (2)', 'edit “Better”: unconfirmed'],
    ],
    [
      'a refused edit and the end',
      edit,
      [answer('refused'), end],
      ['Expired before starting: Hello', 'edit “Better”: refused'],
    ],
    [
      'an edit without an answer and the start',
      edit,
      [answer('unconfirmed'), start],
      ['edit “Better”: refused'],
    ],
    [
      'an edit without an answer, the start and the end of the run',
      edit,
      [answer('unconfirmed'), start, ends('ran')],
      ['edit “Better”: refused'],
    ],
    [
      'an edit that arrived and the start',
      edit,
      [answer('unconfirmed'), shown(11, 'Better', 'cmd-1')],
      [],
    ],
    [
      'a removal without an answer and the end',
      removal,
      [answer('unconfirmed'), end],
      ['Expired before starting: Hello'],
    ],
    [
      'a removal without an answer that arrived',
      removal,
      [answer('unconfirmed'), ends('cancelled'), older],
      [],
    ],
    [
      'a refused removal and the end',
      removal,
      [answer('refused'), end],
      ['Expired before starting: Hello'],
    ],
    ['a removal without an answer and the start', removal, [answer('unconfirmed'), start], []],
    ['a removal and an earlier list', removal, [answer('applied'), older], []],
    ['a review and an earlier list', waiting, [observed('review'), older], ['Needs review: Hello']],
    ['a review and its start', waiting, [observed('review'), start], ['Needs review: Hello']],
    ['a lost runtime and an earlier list', waiting, [observed('uncertain'), older], [notice]],
    [
      'a review and its end',
      waiting,
      [observed('review'), end],
      ['Expired before starting: Hello'],
    ],
    [
      'a status that cannot be read and the list',
      waiting,
      [observed('unknown'), older],
      ['queued: Hello (1)'],
    ],
    ['a status that cannot be read and its start', waiting, [observed('unknown'), start], []],
  ])('%s', (_, before, facts, expected) => {
    for (const order of orders(facts)) expect(screen(change(before, ...order))).toEqual(expected);
  });
});

describe('a message that needs the attention of the person', () => {
  const inReview = change(having(phases.started), shown(11, 'Hello', 'cmd-1'), observed('review'));

  it('says so after its start too, until the server or the person ends it', () => {
    expect(screen(inReview)).toEqual(['Needs review: Hello']);
    for (const end of [
      observed(),
      ends('ran'),
      { type: 'discarded', id: 'key-1' } as const,
    ] as const)
      expect(screen(change(inReview, end))).toEqual([]);
    // The server can still say later that its run was lost, but not what was dismissed.
    expect(screen(change(inReview, observed(), ends('uncertain')))).toHaveLength(1);
    const dismissed = change(inReview, { type: 'discarded', id: 'key-1' });
    expect(change(dismissed, observed('review'), ends('uncertain'))).toBe(dismissed);
  });

  it('is there although this tab has never seen it, with the text of the conversation', () => {
    const found = change(noInput, observed('review', 'cmd-9'));
    expect(screen(found)).toEqual(['Needs review: ']);
    expect(screen(change(found, shown(11, 'From elsewhere', 'cmd-9')))).toEqual([
      'Needs review: From elsewhere',
    ]);
    for (const notice of ['uncertain', 'unknown', undefined] as const)
      expect(change(noInput, observed(notice, 'cmd-9'))).toBe(noInput);
    // The answer to a request of this tab can come later, and that one knows the text.
    const answer = answered({ state: 'accepted', commandId: 'cmd-9' });
    expect(screen(change(having(phases.unconfirmed), observed('review', 'cmd-9'), answer))).toEqual(
      ['Needs review: Hello'],
    );
  });

  it('says what became of it, also if the person dismissed it before as one from elsewhere', () => {
    const unanswered = having(phases.unconfirmed);
    const dismiss = { type: 'discarded', id: 'cmd-1' } as const;
    const answer = answered({ state: 'accepted', commandId: 'cmd-1' });
    for (const [known, end, said] of [
      [[observed('review')], observed('review'), 'Needs review: Hello'],
      [
        [listed(row('cmd-1', 'Hello')), ends('expired')],
        ends('expired'),
        'Expired before starting: Hello',
      ],
    ] as const) {
      const dismissed = change(unanswered, ...known, dismiss);
      expect(dismissed.messages).toEqual(unanswered.messages);
      expect(screen(change(dismissed, answer, end))).toEqual([said]);
    }
    // Sending the text of the other one again does not answer for this one either.
    const again = change(
      unanswered,
      listed(row('cmd-1', 'Hello')),
      ends('expired'),
      { type: 'returned', id: 'cmd-1' },
      press('key-2', 'Hello again'),
    );
    expect(screen(change(again, answer, ends('expired')))).toEqual([
      'Expired before starting: Hello',
      'Sending…: Hello again',
    ]);
    // If it has run, there is nothing left to say. Somebody can also have taken it away.
    const own = [listed(row('cmd-1', 'Hello')), ends('ran'), answer] as const;
    expect(screen(change(unanswered, ...own))).toEqual([]);
    const cancelled = [listed(row('cmd-1', 'Hello')), ends('cancelled'), answer] as const;
    expect(screen(change(unanswered, ...cancelled))).toEqual(['Removed before it started: Hello']);
  });

  it('says that a question about it had no answer, and nothing else changes', () => {
    const says = (input: Input) => messageView(input, input.messages[0]!, NOW);
    const failed = change(inReview, observed('unknown'));
    expect(says(failed)).toEqual({
      ...says(inReview),
      text: `Its status could not be read just now. ${says(inReview).text!}`,
    });
    expect(change(failed, observed('unknown'))).toBe(failed);
    expect(says(change(failed, observed('review')))).toEqual(says(inReview));
  });

  it('comes back with the list if it was only dismissed because nobody could read its status', () => {
    const unread = change(having(phases.accepted), observed('unknown'));
    // Without a press it goes back to the others that wait, as soon as the list names it.
    expect(screen(change(unread, listed(row('cmd-1', 'Hello'))))).toEqual(['queued: Hello (1)']);
    const dismissed = change(unread, { type: 'discarded', id: 'key-1' });
    expect(screen(dismissed)).toEqual([]);
    expect(screen(change(dismissed, listed(row('cmd-1', 'Hello'))))).toEqual(['queued: Hello (1)']);
  });
});

describe('edits and removals of waiting messages', () => {
  const waiting = change(having(phases.accepted), listed(row('cmd-1', 'Hello')));
  const edit = { type: 'changed', key: 'edit-1', commandId: 'cmd-1', text: 'Better' } as const;
  const remove = { type: 'changed', key: 'remove-1', commandId: 'cmd-1' } as const;

  it('shows the new text at once and ignores a list that was read earlier', () => {
    const edited = change(waiting, edit, {
      type: 'change-answered',
      key: 'edit-1',
      result: { state: 'applied', revision: 2 },
    });
    expect(screen(edited)).toEqual(['queued: Better (2)']);
    expect(change(edited, listed(row('cmd-1', 'Hello')))).toBe(edited);
  });

  it('keeps a text that is newer than its answer', () => {
    const applied = {
      type: 'change-answered',
      key: 'edit-1',
      result: { state: 'applied' },
    } as const;
    const editing = change(waiting, edit);
    const elsewhere = change(editing, listed(row('cmd-1', 'Changed once more', 3)), applied);
    expect(screen(elsewhere)).toEqual(['queued: Changed once more (3)']);
    const started = change(editing, shown(11, 'Changed once more', 'cmd-1'), applied);
    expect(started.messages.map((message) => textOf(started, message))).toEqual([
      'Changed once more',
    ]);
  });

  it('does not bring a removed message back', () => {
    const gone = change(waiting, remove, {
      type: 'change-answered',
      key: 'remove-1',
      result: { state: 'applied' },
    });
    expect(screen(gone)).toEqual([]);
    expect(change(gone, listed(row('cmd-1', 'Hello')))).toBe(gone);
  });

  it('drops a removed message while another one still waits', () => {
    const both = change(waiting, listed(row('cmd-1', 'Hello'), row('cmd-2', 'Next')));
    const gone = change(both, remove, {
      type: 'change-answered',
      key: 'remove-1',
      result: { state: 'applied' },
    });
    expect(screen(gone)).toEqual(['queued: Next (1)']);
  });

  it('asks for the revision that the person saw in the editor', () => {
    const newer = change(waiting, listed(row('cmd-1', 'From another tab', 2)));
    expect(change(newer, { ...edit, revision: 1 }).changes).toMatchObject([{ revision: 1 }]);
    expect(change(newer, edit).changes).toMatchObject([{ revision: 2 }]);
  });

  it('keeps its key and its time through a lost answer', () => {
    const held = change(waiting, edit, {
      type: 'change-answered',
      key: 'edit-1',
      result: { state: 'unconfirmed', retryAt: NOW + 40 },
    });
    const again = { type: 'change-repeated', key: 'edit-1' } as const;
    expect(changeInput(held, again, NOW + 39)).toBe(held);
    expect(changeInput(held, again, NOW + 40).changes).toMatchObject([
      { key: 'edit-1', phase: 'sending', text: 'Better' },
    ]);
  });

  it('allows one change of a message at a time and none while its state is unclear', () => {
    const editing = change(waiting, edit);
    expect(change(editing, remove)).toBe(editing);
    const inReview = change(waiting, observed('review'));
    expect(change(inReview, edit)).toBe(inReview);
  });

  const answer = (key: string, result: ChangeResult) =>
    ({ type: 'change-answered', key, result }) as const;
  const noAnswer = { state: 'unconfirmed' } as const;

  it('can be removed after a refused edit, whose text stays to be copied', () => {
    const refused = change(waiting, edit, answer('edit-1', { state: 'refused' }));
    expect(change(refused, { ...edit, key: 'edit-2' })).toBe(refused);
    const removing = change(refused, remove);
    expect(screen(removing)).toEqual([
      'queued: Hello (1)',
      'edit “Better”: refused',
      'removal: sending',
    ]);
    expect(screen(change(removing, answer('remove-1', { state: 'applied' })))).toEqual([
      'edit “Better”: refused',
    ]);
  });

  it.each([
    ['edited', edit],
    ['removed', { ...remove, key: 'remove-2' }],
  ])('can be %s after a refused removal', (_, next) => {
    const refused = change(waiting, remove, answer('remove-1', { state: 'refused' }));
    expect(change(refused, next).changes).toMatchObject([{ key: next.key, phase: 'sending' }]);
    const unanswered = change(waiting, remove, answer('remove-1', noAnswer));
    expect(change(unanswered, next)).toBe(unanswered);
  });

  it('can go out anew if the refusal of an edit was not about its message', () => {
    const busy = { state: 'refused', reason: 'Too many.', retryAt: NOW + 40, anew: true } as const;
    const refused = change(waiting, edit, answer('edit-1', busy));
    expect(refused.changes).toMatchObject([
      { key: 'edit-1', phase: 'refused', reason: 'Too many.' },
    ]);
    const again = { ...edit, key: 'edit-2' };
    expect(changeInput(refused, again, NOW + 39)).toBe(refused);
    expect(changeInput(refused, { ...remove, key: 'remove-2' }, NOW + 39)).toBe(refused);
    // Only the same text takes its place. Another one would throw it away.
    expect(changeInput(refused, { ...again, text: 'Other' }, NOW + 40)).toBe(refused);
    const newer = change(refused, listed(row('cmd-1', 'From another tab', 2)));
    expect(changeInput(newer, again, NOW + 40).changes).toEqual([
      expect.objectContaining({ key: 'edit-2', phase: 'sending', revision: 2 }),
    ]);
    expect(restoredInput(savedInput(refused)).changes).toEqual(refused.changes);
    // Once the message has started, it is too late, and nothing else counts any more.
    for (const over of [shown(11, 'Hello', 'cmd-1'), ends('expired')])
      expect(change(refused, over).changes).toEqual([
        {
          key: 'edit-1',
          commandId: 'cmd-1',
          responseId: 'resp-1',
          revision: 1,
          text: 'Better',
          phase: 'refused',
        },
      ]);
  });

  it('is gone if it never left the page, unless its message has gone on meanwhile', () => {
    const editing = change(waiting, edit);
    const back = answer('edit-1', { state: 'withdrawn' });
    expect(change(editing, back).changes).toEqual([]);
    for (const event of [listed(), observed('review'), shown(11, 'Hello', 'cmd-1')])
      expect(change(editing, event, back).changes).toMatchObject([
        { text: 'Better', phase: 'refused' },
      ]);
  });

  it('keeps why a removal was refused, and the time that the server named', () => {
    const busy = { state: 'refused', reason: 'Too many.', retryAt: NOW + 40 } as const;
    const refused = change(waiting, remove, answer('remove-1', busy));
    expect(refused.changes).toMatchObject([{ phase: 'refused', reason: 'Too many.' }]);
    const again = { ...remove, key: 'remove-2' };
    expect(changeInput(refused, again, NOW + 39)).toBe(refused);
    expect(changeInput(refused, again, NOW + 40).changes).toMatchObject([
      { key: 'remove-2', phase: 'sending' },
    ]);
  });

  it('can still ask about an edit when the message needs a review', () => {
    const inReview = change(waiting, edit, answer('edit-1', noAnswer), observed('review'));
    expect(inReview.changes).toMatchObject([{ key: 'edit-1', phase: 'unconfirmed' }]);
    const asked = change(inReview, { type: 'change-repeated', key: 'edit-1' });
    expect(screen(change(asked, answer('edit-1', { state: 'applied' })))).toEqual([
      'Needs review: Better',
    ]);
    const refused = change(asked, answer('edit-1', { state: 'refused' }));
    expect(screen(refused)).toEqual(['Needs review: Hello', 'edit “Better”: refused']);
  });

  it('says that a removal failed once the server has handed the message to the Agent', () => {
    const removing = change(waiting, remove, answer('remove-1', noAnswer));
    expect(screen(change(removing, listed()))).toEqual([
      'queued: Hello (1)',
      'removal: unconfirmed',
    ]);
    for (const notice of ['review', 'uncertain'] as const) {
      const failed = change(removing, observed(notice));
      expect(failed.changes).toMatchObject([{ key: 'remove-1', phase: 'refused' }]);
      expect(change(failed, { type: 'change-discarded', key: 'remove-1' }).changes).toEqual([]);
      // Then the message stands in the conversation, and that says the same.
      expect(change(failed, shown(11, 'Hello', 'cmd-1')).changes).toEqual([]);
    }
  });

  it('keeps a refused removal, with its reason, when the message needs a review', () => {
    const refused = answer('remove-1', { state: 'refused', reason: 'It was not removed.' });
    const before = change(waiting, remove, refused);
    const after = change(before, observed('review'));
    expect(screen(after)).toEqual(['Needs review: Hello', 'removal: refused']);
    expect(after.changes).toEqual(before.changes);
  });

  it('cannot be dismissed on its way, and is without an answer after a reload', () => {
    const editing = change(waiting, edit);
    expect(change(editing, { type: 'change-discarded', key: 'edit-1' })).toBe(editing);
    const reloaded = restoredInput(savedInput(editing));
    expect(reloaded.changes).toMatchObject([{ key: 'edit-1', phase: 'unconfirmed' }]);
    expect(change(reloaded, { type: 'change-discarded', key: 'edit-1' }).changes).toEqual([]);
  });
});

describe('what a screen shows', () => {
  const view = (phase: Phase, input = inPhase(phase)) => {
    const { status, text, actions } = messageView(input, phases[phase], NOW);
    return [status, text, ...actions.map(({ label, enabled }) => (enabled ? label : `(${label})`))];
  };
  const decide = ['Restore to draft', 'Dismiss'];
  const hides = '“Dismiss” hides it here and does not take it back.';
  it.each([
    ['sending', ['Sending…', undefined]],
    ['checking', ['Checking whether your message arrived…', undefined]],
    ['checking by itself', ['Checking whether your message arrived…', undefined]],
    [
      'unconfirmed',
      [
        'Awaiting confirmation',
        'We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
        'Try again',
        'Dismiss',
      ],
    ],
    [
      'unknown',
      [
        'Not confirmed',
        'We can’t find out whether this message arrived. You signed in again after sending it. Check the conversation before you send it again. “Dismiss” hides it here and does not take it back.',
        ...decide,
      ],
    ],
    ['refused', ['Not sent', undefined, ...decide]],
    ['refused, in the box', ['Not sent', undefined]],
    ['accepted', ['Sent', undefined]],
    ['ended', ['Expired before starting', undefined, ...decide]],
    [
      'lost',
      [
        'We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
        undefined,
        'Dismiss',
      ],
    ],
    ['in review', ['Needs review', hides, 'Refresh status', 'Dismiss']],
    [
      'status unread',
      [
        'Message status could not be confirmed. Refresh status.',
        hides,
        'Refresh status',
        'Dismiss',
      ],
    ],
  ] as const)('%s', (phase, expected) => {
    expect(view(phase)).toEqual(expected);
  });

  it('names the time from which a status can be asked for again', () => {
    const until = NOW + 30_000;
    for (const phase of ['in review', 'status unread'] as const) {
      const held = change(inPhase(phase), { type: 'status-held', until });
      const [status] = view(phase);
      const text = `${retrySentence(until)} ${hides}`;
      expect(view(phase, held)).toEqual([status, text, '(Refresh status)', 'Dismiss']);
      expect(change(held, { type: 'status-held', until: NOW + 1000 })).toBe(held);
      expect(messageView(held, phases[phase], until)).toEqual(
        messageView(inPhase(phase), phases[phase], NOW),
      );
      // A time for sending holds the questions too.
      expect(view(phase, { ...inPhase(phase), retryAt: until })).toEqual(view(phase, held));
      // It holds no message, and a new page asks at once.
      expect(composer(held, NOW).canSend).toBe(true);
      expect(savedInput(held)).toEqual(savedInput(inPhase(phase)));
    }
  });

  it('repeats no text that stands in the box or perhaps in the conversation', () => {
    const showsText = (phase: Phase, ...events: readonly InputEvent[]) =>
      messageView(change(inPhase(phase), ...events), phases[phase], NOW).showsText;
    expect(showsText('accepted')).toBe(true);
    expect(showsText('accepted', shown(10, 'Hello'))).toBe(true);
    expect(showsText('accepted', shown(11, 'Something else'))).toBe(true);
    expect(showsText('accepted', shown(11, 'Hello', 'cmd-9'))).toBe(true);
    expect(showsText('accepted', shown(11, 'Hello'))).toBe(false);
    const early = { ...phases.accepted, from: { ...hello.from!, after: 0 } };
    expect(messageView(change(having(early), shown(11, 'Hello')), early).showsText).toBe(true);
    expect(showsText('unconfirmed', shown(11, 'Hello'))).toBe(true);
    expect(showsText('refused, in the box')).toBe(false);
  });

  it('holds the button exactly as long as the composer', () => {
    const held = { ...having(phases.unconfirmed), retryAt: NOW + 40 };
    expect(view('unconfirmed', held)).toContain('(Try again)');
    expect(view('unconfirmed', { ...held, retryAt: NOW })).toContain('Try again');
  });

  it('offers to restore a text only into a box without another one', () => {
    const other = { ...phases.refused, id: 'key-2' };
    const input = { ...having(phases.refused, other), inBox: 'key-2' };
    expect(view('refused', input)).toContain('(Restore to draft)');
  });
});
