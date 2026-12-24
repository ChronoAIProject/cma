import { describe, expect, it } from 'vitest';
import {
  changeInput,
  composer,
  messageView,
  noInput,
  perhapsShown,
  repeatable,
  restoredInput,
  savedInput,
  type Input,
  type InputEvent,
  type InputMessage,
  type MessageResult,
  type QueueChange,
  type QueueRow,
} from './input';

const NOW = 1000;
const change = (input: Input, ...events: readonly InputEvent[]) =>
  events.reduce((state, event) => changeInput(state, event, NOW), input);

const hello: Omit<InputMessage, 'delivery'> = {
  id: 'key-1',
  text: 'Hello',
  request: { kind: 'message' },
  from: { signIn: 'sign-in-1', after: 10 },
};
const phases = {
  sending: { ...hello, delivery: { phase: 'sending' } },
  checking: { ...hello, delivery: { phase: 'checking' } },
  'checking by itself': { ...hello, delivery: { phase: 'checking', automatic: true } },
  unconfirmed: { ...hello, delivery: { phase: 'unconfirmed' } },
  unknown: { ...hello, delivery: { phase: 'unknown', because: 'signed-in-again' } },
  'unknown, in the box': {
    ...hello,
    delivery: { phase: 'unknown', because: 'signed-in-again' },
    inBox: true,
  },
  refused: { ...hello, delivery: { phase: 'refused' } },
  'refused, in the box': { ...hello, delivery: { phase: 'refused' }, inBox: true },
  accepted: { ...hello, delivery: { phase: 'accepted', commandId: 'cmd-1' } },
  ended: { ...hello, delivery: { phase: 'ended', outcome: 'expired' } },
  'ended, in the box': {
    ...hello,
    delivery: { phase: 'ended', outcome: 'expired' },
    inBox: true,
  },
} as const satisfies Record<string, InputMessage>;
type Phase = keyof typeof phases;
const allPhases = Object.keys(phases) as Phase[];
const having = (...messages: readonly InputMessage[]): Input => ({ ...noInput, messages });

const answered = (result: MessageResult): InputEvent => ({ type: 'answered', id: 'key-1', result });
const shown = (sequence: number, text: string, commandId?: string): InputEvent => ({
  type: 'conversation',
  messages: [{ sequence, text, commandId }],
});
const fromRequest = (to: Phase) => ({ sending: to, checking: to, 'checking by itself': to });

/** The phase after the event. A phase that is not listed stays exactly as it is. */
const table: Record<string, { event: InputEvent; to: Partial<Record<Phase, Phase | 'gone'>> }> = {
  'a person asks': {
    event: { type: 'asked', id: 'key-1' },
    to: { unconfirmed: 'checking' },
  },
  'the page asks by itself': {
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
    },
  },
  'the conversation shows its command': {
    event: shown(11, 'Hello, edited', 'cmd-1'),
    to: { accepted: 'gone' },
  },
  'the conversation shows the same text of another command': {
    event: shown(11, 'Hello', 'cmd-9'),
    to: {},
  },
  'the waiting message was removed': {
    event: { type: 'ended', commandId: 'cmd-1', text: 'Hello', outcome: 'removed' },
    to: { accepted: 'gone' },
  },
  'access is being checked': {
    event: { type: 'availability', blocked: 'checking-access' },
    to: {},
  },
};

describe('every phase and every event', () => {
  for (const [name, { event, to }] of Object.entries(table))
    it.each(allPhases)(`${name}: %s`, (phase) => {
      const before = having(phases[phase]);
      const after = change(before, event);
      const next = to[phase] ?? phase;
      expect(after.messages).toEqual(next === 'gone' ? [] : [phases[next]]);
      if (next === phase) expect(after.messages[0]).toBe(before.messages[0]);
      if (next === phase && 'id' in event) expect(after).toBe(before);
    });

  it('keeps the command of a waiting message that ends, and shows one from elsewhere', () => {
    const event = { type: 'ended', commandId: 'cmd-1', text: 'Hello', outcome: 'expired' } as const;
    expect(change(having(phases.accepted), event).messages).toEqual([phases.ended]);
    expect(change(noInput, event).messages).toEqual([
      { id: 'cmd-1', text: 'Hello', delivery: phases.ended.delivery },
    ]);
    const dismissed = change(noInput, event, { type: 'discarded', id: 'cmd-1' });
    expect(dismissed.messages).toEqual([]);
    expect(change(dismissed, event)).toBe(dismissed);
  });

  it('goes on under another key only while the press is on its way', () => {
    const event = {
      type: 'rekeyed',
      id: 'key-1',
      to: 'key-2',
      request: { kind: 'message', afterTurn: 3 },
    } as const;
    for (const phase of allPhases) {
      const before = having(phases[phase]);
      const after = change(before, event);
      if (phase === 'sending')
        expect(after.messages).toEqual([
          { ...phases.sending, id: 'key-2', request: event.request },
        ]);
      else expect(after).toBe(before);
    }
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
    const before = having(phases[phase]);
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
    const after = change(having(phases['refused, in the box']), press('key-2', 'Yes', false));
    expect(after.messages.map(({ id }) => id)).toEqual(['key-1', 'key-2']);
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
    }
  });
});

describe('sending the same request again', () => {
  const asked = having(phases.checking);
  const seen = (...events: readonly InputEvent[]) =>
    repeatable(change(asked, ...events), 'key-1', 'sign-in-1');

  it('needs the sign-in and the conversation of the press', () => {
    expect(seen()).toBe(true);
    expect(seen(shown(10, 'Earlier', 'cmd-0'))).toBe(true);
    expect(repeatable(asked, 'key-1', 'sign-in-2')).toBe('signed-in-again');
    expect(repeatable(having({ ...phases.checking, from: undefined }), 'key-1', 'sign-in-1')).toBe(
      'not-recorded',
    );
  });

  it('stops at any later message that this tab cannot attribute', () => {
    expect(seen(shown(11, 'Hello', 'cmd-9'))).toBe('moved-on');
    expect(seen(shown(11, 'Edited elsewhere', 'cmd-9'))).toBe('moved-on');
    expect(seen(shown(11, 'Something without a command'))).toBe('moved-on');
    expect(seen({ type: 'queue', rows: [row('cmd-9', 'Hello')] })).toBe('moved-on');
    expect(seen({ type: 'queue', rows: [row('cmd-9', 'Something else')] })).toBe(true);
  });

  it('is not stopped by the other messages of this tab', () => {
    const later = { ...phases.accepted, id: 'key-2', text: 'Second' };
    const both = having(phases.unconfirmed, later);
    const state = change(both, shown(11, 'Second', 'cmd-1'), { type: 'asked', id: 'key-1' });
    expect(state.messages.map(({ id }) => id)).toEqual(['key-1']);
    expect(repeatable(state, 'key-1', 'sign-in-1')).toBe(true);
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
        expect(asks(having(phases[phase]), shown(11, 'Hello', 'cmd-9'))).toEqual([]);
  });

  it('is not the message of this tab that just started with the same text', () => {
    const both = having(phases.unconfirmed, { ...phases.accepted, id: 'key-2' });
    expect(asks(both, shown(11, 'Hello', 'cmd-1'))).toEqual([]);
  });

  const interruption: InputMessage = {
    ...phases.unconfirmed,
    request: { kind: 'interrupt', responseId: 'resp-1', turn: 9, revision: 2 },
  };
  it.each([
    ['the next message', [shown(11, 'Hello', 'cmd-9')], []],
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

  it('that interrupts is one of two equal ones, so the other stays', () => {
    const twins = having(interruption, { ...interruption, id: 'key-2' });
    expect(change(twins, shown(11, 'Hello', 'cmd-9')).messages).toMatchObject([{ id: 'key-2' }]);
  });
});

function row(commandId: string, text: string, revision = 1): QueueRow {
  return { commandId, responseId: 'resp-1', text, revision };
}

describe('edits and removals of waiting messages', () => {
  const waiting = change(having(phases.accepted), { type: 'queue', rows: [row('cmd-1', 'Hello')] });
  const edit = { type: 'changed', key: 'edit-1', commandId: 'cmd-1', text: 'Better' } as const;
  const remove = { type: 'changed', key: 'remove-1', commandId: 'cmd-1' } as const;
  const lost = (key: string): InputEvent => ({
    type: 'change-answered',
    key,
    result: { state: 'unconfirmed' },
  });

  it('shows the new text at once and ignores a list that was read earlier', () => {
    const edited = change(waiting, edit, {
      type: 'change-answered',
      key: 'edit-1',
      result: { state: 'applied', revision: 2 },
    });
    expect(edited.changes).toEqual([]);
    expect(edited.messages[0]!.text).toBe('Better');
    expect(edited.queue).toEqual([row('cmd-1', 'Better', 2)]);
    expect(change(edited, { type: 'queue', rows: [row('cmd-1', 'Hello')] })).toBe(edited);
  });

  it('does not bring a removed message back', () => {
    const gone = change(waiting, remove, {
      type: 'change-answered',
      key: 'remove-1',
      result: { state: 'applied' },
    });
    expect([gone.messages, gone.queue, gone.changes]).toEqual([[], [], []]);
    expect(change(gone, { type: 'queue', rows: [row('cmd-1', 'Hello')] })).toBe(gone);
  });

  it('drops a removed message while another one still waits', () => {
    const both = change(waiting, {
      type: 'queue',
      rows: [row('cmd-1', 'Hello'), row('cmd-2', 'Next')],
    });
    const gone = change(both, remove, {
      type: 'change-answered',
      key: 'remove-1',
      result: { state: 'applied' },
    });
    expect(gone.messages).toEqual([]);
    expect(gone.queue).toEqual([row('cmd-2', 'Next')]);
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
    const unclear = change(waiting, {
      type: 'queue',
      rows: [{ ...row('cmd-1', 'Hello'), notice: 'review' }],
    });
    expect(change(unclear, edit)).toBe(unclear);
  });

  it('keeps the text of an edit that came too late and drops a late removal', () => {
    const started = shown(11, 'Hello', 'cmd-1');
    const tooLate: Partial<QueueChange> = { key: 'edit-1', phase: 'refused', text: 'Better' };
    expect(change(waiting, edit, lost('edit-1'), started).changes).toMatchObject([tooLate]);
    expect(change(waiting, edit, started, lost('edit-1')).changes).toMatchObject([tooLate]);
    expect(change(waiting, remove, lost('remove-1'), started).changes).toEqual([]);
    expect(change(waiting, remove, started, lost('remove-1')).changes).toEqual([]);
    // The message started with the new text, so the edit did arrive.
    expect(change(waiting, edit, lost('edit-1'), shown(11, 'Better', 'cmd-1')).changes).toEqual([]);
  });
});

describe('what a screen shows', () => {
  const view = (phase: Phase, input = having(phases[phase])) => {
    const { status, text, actions } = messageView(input, phases[phase], NOW);
    return [status, text, ...actions.map(({ label, enabled }) => (enabled ? label : `(${label})`))];
  };
  const decide = ['Restore to draft', 'Dismiss'];
  it.each([
    ['sending', ['Sending…', undefined]],
    ['checking', ['Checking your message receipt', undefined]],
    ['checking by itself', ['Checking your message receipt', undefined]],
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
  ] as const)('%s', (phase, expected) => {
    expect(view(phase)).toEqual(expected);
  });

  it('says that a message waits', () => {
    const input = change(having(phases.accepted), { type: 'queue', rows: [row('cmd-1', 'Hello')] });
    expect(view('accepted', input)[0]).toBe('Queued');
  });

  it('holds the button exactly as long as the composer', () => {
    const held = { ...having(phases.unconfirmed), retryAt: NOW + 40 };
    expect(view('unconfirmed', held)).toContain('(Try again)');
    expect(view('unconfirmed', { ...held, retryAt: NOW })).toContain('Try again');
  });

  it('offers to restore a text only into a box without another one', () => {
    const other = { ...phases['refused, in the box'], id: 'key-2' };
    expect(view('refused', having(phases.refused, other))).toContain('(Restore to draft)');
  });
});
