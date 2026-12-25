import { describe, expect, it } from 'vitest';
import {
  changeStop,
  currentStop,
  mayRequestStop,
  noStop,
  STOP_OVERDUE_MS,
  stopState,
  stopView,
  stopWaitText,
  type SavedStop,
  type Stop,
  type StopEvent,
  type StopRequest,
  type StopState,
  type StopStep,
} from './stop';

const target = { turn: '1', responseId: 'resp_1' };
const other = { turn: '3', responseId: 'resp_2' };

const stopping = {
  phase: 'stopping',
  withMessage: false,
  commandId: 'cmd_a',
  since: 0,
  overdue: false,
  delivery: 'pending',
} as const satisfies StopRequest;
const recovery = {
  phase: 'needs_recovery',
  withMessage: false,
  retryAt: undefined,
  waiting: undefined,
} as const;
const phases = {
  ready: { phase: 'ready' },
  sending: { phase: 'sending', withMessage: false },
  stopping,
  overdue: { ...stopping, overdue: true },
  checking: { phase: 'checking' },
  retrying: { phase: 'retrying' },
  'needs check': { ...recovery, action: 'check' },
  'needs retry': { ...recovery, action: 'retry' },
  failed: { phase: 'failed' },
} as const satisfies Record<string, StopRequest>;
type Phase = keyof typeof phases;
const allPhases = Object.keys(phases) as Phase[];

const accepted: readonly SavedStop[] = [{ state: 'accepted', commandId: 'cmd_a' }];
const unanswered: readonly SavedStop[] = [{ state: 'unanswered' }];
const repeatable: readonly SavedStop[] = [{ state: 'repeatable' }];

interface Row {
  readonly event: StopEvent;
  readonly now?: number;
  /** The phase after the event. A phase that is not listed stays exactly as it is. */
  readonly changes: Partial<Record<Phase, Phase>>;
  /** The command is remembered as not delivered, whatever the page shows. */
  readonly remembers?: string;
}
const everyPhaseTo = (phase: Phase) =>
  Object.fromEntries(allPhases.map((from) => [from, phase])) as Record<Phase, Phase>;

const table: Record<string, Row> = {
  pressed: {
    event: { type: 'pressed', target },
    changes: {
      ready: 'sending',
      failed: 'sending',
      // The Computer panel can ask for a Stop while the composer's button is disabled.
      checking: 'sending',
      retrying: 'sending',
      'needs check': 'sending',
      'needs retry': 'sending',
    },
  },
  'check continues': {
    event: { type: 'continued', target, action: 'check' },
    changes: { 'needs check': 'checking', 'needs retry': 'checking' },
  },
  'retry continues': {
    event: { type: 'continued', target, action: 'retry' },
    changes: { 'needs check': 'retrying', 'needs retry': 'retrying' },
  },
  'restored an accepted request': {
    event: { type: 'restored', target, saved: accepted },
    changes: {
      ready: 'stopping',
      'needs check': 'stopping',
      'needs retry': 'stopping',
    },
  },
  'restored an unanswered request': {
    event: { type: 'restored', target, saved: unanswered },
    changes: {
      ready: 'needs check',
      'needs retry': 'needs check',
      failed: 'needs check',
    },
  },
  'restored a repeatable request': {
    event: { type: 'restored', target, saved: repeatable },
    changes: {
      ready: 'needs retry',
      'needs check': 'needs retry',
      failed: 'needs retry',
    },
  },
  'restored nothing': {
    event: { type: 'restored', target },
    changes: { 'needs check': 'ready', 'needs retry': 'ready' },
  },
  'settled as accepted': {
    event: { type: 'settled', target, saved: accepted },
    changes: {
      ready: 'stopping',
      sending: 'stopping',
      checking: 'stopping',
      retrying: 'stopping',
      'needs check': 'stopping',
      'needs retry': 'stopping',
    },
  },
  'settled without an answer': {
    event: { type: 'settled', target, saved: unanswered },
    changes: {
      ready: 'needs check',
      sending: 'needs check',
      checking: 'needs check',
      retrying: 'needs check',
      'needs retry': 'needs check',
      failed: 'needs check',
    },
  },
  'settled as repeatable': {
    event: { type: 'settled', target, saved: repeatable },
    changes: {
      ready: 'needs retry',
      sending: 'needs retry',
      checking: 'needs retry',
      retrying: 'needs retry',
      'needs check': 'needs retry',
      failed: 'needs retry',
    },
  },
  'settled with nothing saved': {
    event: { type: 'settled', target },
    changes: {
      sending: 'ready',
      checking: 'ready',
      retrying: 'ready',
      'needs check': 'ready',
      'needs retry': 'ready',
    },
  },
  'the delivery failed': {
    event: { type: 'delivery', target, commandId: 'cmd_a', result: 'failed' },
    changes: { stopping: 'failed', overdue: 'failed' },
    remembers: 'cmd_a',
  },
  'another command was delivered': {
    event: { type: 'delivery', target, commandId: 'cmd_b', result: 'delivered' },
    changes: {},
  },
  'just under 30 seconds passed': {
    event: { type: 'time', at: 0 },
    now: STOP_OVERDUE_MS - 1,
    changes: {},
  },
  '30 seconds passed': {
    event: { type: 'time', at: 0 },
    now: STOP_OVERDUE_MS,
    changes: { stopping: 'overdue' },
  },
  'the response ended': { event: { type: 'response' }, changes: everyPhaseTo('ready') },
  'another response runs': {
    event: { type: 'response', target: other },
    changes: everyPhaseTo('ready'),
  },
};

/** A failed Stop knows which command never arrived. */
const at = (phase: Phase): Stop => ({
  target,
  request: phases[phase],
  undelivered: phase === 'failed' ? ['cmd_a'] : [],
});

describe('every phase and every event', () => {
  for (const [name, { event, now = 0, changes, remembers }] of Object.entries(table))
    it.each(allPhases)(`${name}: %s`, (phase) => {
      const before = at(phase);
      const after = changeStop(before, event, now);
      const expected = changes[phase];
      if (remembers) {
        expect(after.undelivered).toEqual([remembers]);
        if (expected === undefined) expect(after.request).toBe(before.request);
        else expect(after.request).toEqual(phases[expected]);
        return;
      }
      if (expected === undefined || (expected === phase && event.type !== 'response'))
        expect(after).toBe(before);
      else expect(after.request).toEqual(phases[expected]);
    });

  it('knows a response by its turn until the response has an identity', () => {
    const early = changeStop(noStop, { type: 'response', target: { turn: '1' } }, 0);
    const pressed = changeStop(early, { type: 'pressed', target: { turn: '1' } }, 0);
    const bound = changeStop(pressed, { type: 'response', target }, 0);
    expect(bound).toEqual({
      target,
      blocked: undefined,
      request: phases.sending,
      undelivered: [],
    });
    expect(changeStop(bound, { type: 'response', target: { turn: '1' } }, 0)).toBe(bound);
  });

  it('follows the later of two waits, also when nothing was saved', () => {
    const settle = (saved: SavedStop | undefined, retryAt?: number, from: Phase = 'sending') =>
      changeStop(at(from), { type: 'settled', target, saved: saved && [saved], retryAt }, 0)
        .request;
    expect(settle({ state: 'repeatable', retryAt: 40 }, 90)).toMatchObject({ retryAt: 90 });
    expect(settle({ state: 'repeatable', retryAt: 90 }, 40)).toMatchObject({ retryAt: 90 });
    expect(settle({ state: 'unanswered' }, 40)).toMatchObject({ action: 'check', retryAt: 40 });
    const wait = { ...recovery, action: 'retry', retryAt: 40, waiting: true };
    expect(settle(undefined, 40)).toEqual(wait);
    // An earlier Stop that failed is still saved.
    expect(settle({ state: 'accepted', commandId: 'cmd_a' }, 40, 'failed')).toEqual(wait);
  });

  it('never repeats a wait for a message that carries the Stop', () => {
    const sent = changeStop(at('ready'), { type: 'pressed', target, withMessage: true }, 0);
    const saved = [{ state: 'accepted', commandId: 'cmd_a', withMessage: true }] as const;
    const waiting = changeStop(sent, { type: 'settled', target, saved }, 0);
    expect(changeStop(waiting, { type: 'time', at: 0 }, 10 * STOP_OVERDUE_MS)).toBe(waiting);
    const failed = changeStop(
      waiting,
      { type: 'delivery', target, commandId: 'cmd_a', result: 'failed' },
      0,
    );
    expect(failed.request).toEqual({ phase: 'ready' });
    expect(changeStop(failed, { type: 'restored', target, saved }, 0)).toBe(failed);
  });

  it('starts a new wait for a second accepted command only', () => {
    const again = changeStop(at('overdue'), { type: 'settled', target, saved: accepted }, 50);
    expect(again.request).toBe(phases.overdue);
    const second = changeStop(
      at('failed'),
      { type: 'settled', target, saved: [{ state: 'accepted', commandId: 'cmd_b' }] },
      50,
    );
    expect(second.request).toEqual({ ...stopping, commandId: 'cmd_b', since: 50 });
    // The page opens again with the record of the command that never arrived.
    expect(changeStop(at('failed'), { type: 'restored', target, saved: accepted }, 50)).toEqual(
      at('failed'),
    );
  });
});

describe('a plain Stop and a message that interrupts the same response', () => {
  const plain = (state: SavedStop['state'], revision = 1): SavedStop => ({
    ...(state === 'accepted' ? { state, commandId: 'cmd_a' } : { state }),
    revision,
  });
  const message = (state: 'accepted' | 'repeatable', revision = 1): SavedStop => ({
    ...(state === 'accepted' ? { state, commandId: 'cmd_b' } : { state }),
    withMessage: true,
    revision,
  });
  const rows: readonly [string, SavedStop, SavedStop, string[], 'plain' | 'message'][] = [
    [
      'both on their way, the message is newer',
      plain('accepted'),
      message('accepted', 2),
      [],
      'message',
    ],
    [
      'both on their way, the Stop is newer',
      plain('accepted', 2),
      message('accepted'),
      [],
      'plain',
    ],
    ['the Stop failed', plain('accepted'), message('accepted', 2), ['cmd_a'], 'message'],
    ['the older message failed', plain('accepted', 2), message('accepted'), ['cmd_b'], 'plain'],
    ['the newer message failed', plain('accepted'), message('accepted', 2), ['cmd_b'], 'plain'],
    [
      'both failed, the message is newer',
      plain('accepted'),
      message('accepted', 2),
      ['cmd_b', 'cmd_a'],
      'message',
    ],
    [
      'both failed, the Stop is newer',
      plain('accepted', 2),
      message('accepted'),
      ['cmd_a', 'cmd_b'],
      'plain',
    ],
    [
      'both failed at one revision, the Stop last',
      plain('accepted'),
      message('accepted'),
      ['cmd_b', 'cmd_a'],
      'plain',
    ],
    [
      'both failed at one revision, the message last',
      plain('accepted'),
      message('accepted'),
      ['cmd_a', 'cmd_b'],
      'message',
    ],
    ['the message is unresolved', plain('accepted'), message('repeatable', 2), [], 'plain'],
    [
      'the message is unresolved, the Stop failed',
      plain('accepted'),
      message('repeatable', 2),
      ['cmd_a'],
      'message',
    ],
    ['the Stop is unanswered', plain('unanswered', 2), message('accepted'), [], 'plain'],
    ['the Stop can be repeated', plain('repeatable', 2), message('accepted'), ['cmd_b'], 'plain'],
  ];
  it.each(rows)('%s', (_name, stop, pair, undelivered, expected) => {
    const current = expected === 'plain' ? stop : pair;
    expect(currentStop([pair, stop], undelivered)).toBe(current);
    expect(currentStop([stop, pair], undelivered)).toBe(current);
  });

  const deliver = (stop: Stop, commandId: string, saved: readonly SavedStop[]) =>
    changeStop(stop, { type: 'delivery', target, commandId, result: 'failed', saved }, 0);

  it('shows the message on its way after the Stop failed', () => {
    const saved = [message('accepted', 2), plain('accepted')];
    const sent = changeStop(at('failed'), { type: 'pressed', target, withMessage: true }, 0);
    expect(sent.request).toEqual({ phase: 'sending', withMessage: true });
    expect(changeStop(sent, { type: 'settled', target, saved }, 0).request).toMatchObject({
      phase: 'stopping',
      commandId: 'cmd_b',
    });
  });

  it('follows the other request when the current one failed', () => {
    const saved = [message('accepted', 2), plain('accepted')];
    const opened = changeStop(at('ready'), { type: 'restored', target, saved }, 0);
    expect(opened.request).toMatchObject({ phase: 'stopping', commandId: 'cmd_b' });
    const fallback = deliver(opened, 'cmd_b', saved);
    expect(fallback.request).toEqual(stopping);
    expect(deliver(fallback, 'cmd_a', saved).request).toEqual(phases.ready);
  });

  it('remembers the failure of a request that is not the current one', () => {
    const saved = [message('accepted'), plain('accepted', 2)];
    const heard = deliver(at('checking'), 'cmd_b', saved);
    expect(heard.request).toBe(phases.checking);
    // The Stop was refused, so only the message is left.
    const left = changeStop(heard, { type: 'settled', target, saved: [saved[0]!] }, 0);
    expect(left.request).toEqual(phases.ready);
  });

  it('starts no plain Stop while one is on its way', () => {
    const may = (phase: Phase, event: Partial<StopEvent>) =>
      mayRequestStop(at(phase), { type: 'pressed', target, ...event } as Parameters<
        typeof mayRequestStop
      >[1]);
    for (const phase of allPhases) {
      const waits = phase === 'stopping' || phase === 'overdue';
      expect(may(phase, { takeover: true }), phase).toBe(!waits);
      expect(may(phase, { type: 'continued', action: 'retry' }), phase).toBe(!waits);
      expect(may(phase, { type: 'continued', action: 'check' }), phase).toBe(true);
      expect(may(phase, { withMessage: true }), phase).toBe(true);
      expect(may(phase, { target: other }), phase).toBe(true);
    }
  });
});

describe('what is offered is taken, and nothing else', () => {
  const ends: Record<string, readonly SavedStop[]> = {
    'nothing saved': [],
    'no answer': unanswered,
    refused: repeatable,
    'a message without an answer': [{ state: 'unanswered', withMessage: true }],
    'a refused message': [{ state: 'repeatable', withMessage: true }],
  };
  const waited = (saved: readonly SavedStop[]) =>
    changeStop(at('sending'), { type: 'settled', target, saved, retryAt: 40 }, 0);
  const passed = (stop: Stop, at: number) => changeStop(stop, { type: 'time', at }, 0);
  const states: Record<string, Stop> = {
    ...Object.fromEntries(allPhases.map((phase) => [phase, at(phase)])),
    ...Object.fromEntries(
      Object.entries(ends).flatMap(([name, saved]) => [
        [`${name}, no time`, changeStop(at('sending'), { type: 'settled', target, saved }, 0)],
        [`${name}, before the time`, passed(waited(saved), 39)],
        [`${name}, at the time`, passed(waited(saved), 40)],
      ]),
    ),
  };

  it.each(Object.entries(states))('%s', (name, stop) => {
    const { enabled, next } = stopView(stopState(stop));
    expect(mayRequestStop(stop, { type: 'pressed', target })).toBe(enabled);
    const steps = (['check', 'retry'] as const).filter((action) => action === next?.action);
    for (const action of steps)
      expect(mayRequestStop(stop, { type: 'continued', target, action })).toBe(!next?.waiting);
    if (!name.endsWith('before the time')) return;
    expect(enabled).toBe(false);
    for (const event of [
      { type: 'pressed', target, takeover: true },
      { type: 'continued', target, action: 'check' },
      { type: 'continued', target, action: 'retry' },
    ] as const)
      expect(mayRequestStop(stop, event), event.type).toBe(false);
  });

  it.each(Object.entries(ends))('keeps the time when this is read again: %s', (_, saved) => {
    const again = changeStop(waited(saved), { type: 'restored', target, saved }, 0);
    expect(stopView(stopState(passed(again, 39))).enabled).toBe(false);
    expect(stopState(again)).toMatchObject({ retryAt: 40, waiting: true });
    const over = changeStop(passed(again, 40), { type: 'restored', target, saved }, 0);
    expect(stopState(over)).not.toHaveProperty('waiting', true);
  });

  it('does not hold another response to the time that was named for this one', () => {
    const next = changeStop(waited(repeatable), { type: 'response', target: other }, 0);
    expect(stopView(stopState(next)).enabled).toBe(true);
    expect(mayRequestStop(next, { type: 'pressed', target: other })).toBe(true);
  });
});

describe('a response that cannot be stopped now', () => {
  const press = { type: 'pressed', target } as const;

  it.each(['checking', 'checking-access', 'unbound'] as const)(
    'takes no press, but a message that interrupts it (%s)',
    (reason) => {
      const blocked = changeStop(at('ready'), { type: 'availability', reason }, 0);
      expect(mayRequestStop(blocked, press)).toBe(false);
      expect(mayRequestStop(blocked, { ...press, withMessage: true })).toBe(true);
    },
  );

  it('takes the next step only when the time that the server has named is over', () => {
    const waiting = changeStop(
      at('sending'),
      { type: 'settled', target, saved: [{ state: 'repeatable', retryAt: 5 }] },
      0,
    );
    const later = (at: number) => changeStop(waiting, { type: 'time', at }, 0);
    const again = { type: 'continued', target, action: 'retry' } as const;
    for (const step of [{ ...press, takeover: true }, again]) {
      expect(mayRequestStop(waiting, step)).toBe(false);
      expect(mayRequestStop(later(4), step)).toBe(false);
      expect(mayRequestStop(later(5), step)).toBe(true);
    }
  });

  it.each(['inactive', 'unsupported'] as const)(
    'keeps what a press has learned until there is another response or a new reading (%s)',
    (refused) => {
      const learned = changeStop(at('sending'), { type: 'settled', target, refused }, 0);
      expect(stopState(learned)).toEqual({ phase: 'unavailable', reason: refused });
      expect(stopView(stopState(learned))).toMatchObject({
        enabled: false,
        text: expect.any(String) as string,
      });
      expect(mayRequestStop(learned, press)).toBe(false);
      const again: readonly StopEvent[] = [
        { type: 'response', target: other },
        { type: 'renewed' },
      ];
      for (const event of again)
        expect(stopState(changeStop(learned, event, 0))).toEqual(phases.ready);
      expect(stopState(changeStop(learned, { type: 'availability' }, 0))).toEqual(
        stopState(learned),
      );
    },
  );
});

it('offers "Check status" again only after the conversation was read', () => {
  const next = { action: 'reload', label: 'Check status' };
  for (const phase of ['overdue', 'failed'] as const) {
    const before = at(phase);
    expect(stopView(stopState(before)).next).toEqual(next);
    const reading = changeStop(before, { type: 'rereading', active: true }, 0);
    expect(stopView(stopState(reading)).next).toEqual({ ...next, working: true });
    // One object for one state, because screens compare it.
    expect(stopState(reading)).toBe(stopState(reading));
    const after = changeStop(reading, { type: 'rereading', active: false }, 0);
    expect(stopState(after)).toBe(stopState(before));
  }
});

describe('a Stop of the older protocol, which names no command', () => {
  const early = { turn: '1' };
  const accept = (now: number, stop = changeStop(noStop, { type: 'response', target: early }, 0)) =>
    changeStop(
      changeStop(stop, { type: 'pressed', target: early }, now),
      { type: 'settled', target: early, saved: [{ state: 'accepted' }] },
      now,
    );
  const late = changeStop(accept(0), { type: 'time', at: 0 }, STOP_OVERDUE_MS);

  it('can be asked again only after 30 seconds', () => {
    const waiting = accept(0);
    expect(changeStop(waiting, { type: 'pressed', target: early }, 1)).toBe(waiting);
    expect(mayRequestStop(waiting, { type: 'pressed', target: early })).toBe(false);
    expect(mayRequestStop(late, { type: 'pressed', target: early })).toBe(true);
    expect(stopView(stopState(waiting)).enabled).toBe(false);
    expect(stopView(stopState(late))).toEqual({
      label: 'Stop response',
      enabled: true,
      inProgress: false,
      atReply: true,
      text: 'Interruption is not confirmed yet.',
      next: { action: 'reload', label: 'Check status' },
    });
    expect(accept(STOP_OVERDUE_MS, late).request).toMatchObject({
      phase: 'stopping',
      since: STOP_OVERDUE_MS,
      overdue: false,
    });
  });

  it('cannot be asked again while something else prevents a press', () => {
    const blocked = changeStop(late, { type: 'availability', reason: 'checking' }, 0);
    expect(stopState(blocked)).toEqual({ phase: 'unavailable', reason: 'checking' });
  });
});

describe('what a screen shows', () => {
  const next = (action: string, label: string) => ({ action, label });
  const shows: readonly [StopState, object][] = [
    [phases.ready, { label: 'Stop response', enabled: true, atReply: false }],
    [phases.sending, { label: 'Stopping response', enabled: false, text: 'Stopping…' }],
    [stopping, { label: 'Stopping response', enabled: false, text: 'Stopping…' }],
    [
      phases.overdue,
      {
        label: 'Stopping response',
        text: 'Interruption is not confirmed yet.',
        buttonText: 'Stopping…',
        next: next('reload', 'Check status'),
      },
    ],
    [
      { ...stopping, delivery: 'unreadable' },
      {
        label: 'Stopping response',
        text: 'We couldn’t check this action. Reload the conversation to try again.',
        buttonText: 'Stopping…',
        next: next('reload', 'Check status'),
      },
    ],
    [phases.checking, { label: 'Stop response', enabled: false, text: 'Checking Stop request…' }],
    [phases.retrying, { label: 'Stop response', enabled: false, text: 'Checking Stop request…' }],
    [
      phases['needs check'],
      { enabled: false, text: 'The reply is still running.', next: next('check', 'Check status') },
    ],
    [
      phases['needs retry'],
      {
        enabled: false,
        text: 'The reply is still running.',
        next: next('retry', 'Try stopping again'),
      },
    ],
    [
      phases.failed,
      {
        enabled: true,
        text: 'The Stop request could not be delivered.',
        next: next('reload', 'Check status'),
      },
    ],
    [
      { phase: 'unavailable', reason: 'denied' },
      { enabled: false, text: 'Only the owner can stop this response.', atReply: false },
    ],
  ];
  it.each(shows)('%j', (state, expected) => {
    expect(stopView(state)).toMatchObject(expected);
  });

  it('does not claim that a reply runs when the page cannot tell', () => {
    expect(stopView(phases['needs retry'], false).text).toBe(
      'We couldn’t confirm the reply stopped.',
    );
  });

  it('counts down in the visible text and not in the announcement', () => {
    expect(stopWaitText('retry', 5)).toEqual({
      message: 'The server is busy. You can try stopping again in 5s.',
      announcement: 'The server is busy. You can try stopping again soon.',
    });
    expect(stopWaitText('retry', undefined).message).toBe('You can try stopping again now.');
    expect(stopWaitText('check', 5).message).toBe('The server is busy. You can check again in 5s.');
  });

  it.each(allPhases)('hides %s while access is unknown and keeps it for other reasons', (phase) => {
    const hidden = changeStop(at(phase), { type: 'availability', reason: 'checking-access' }, 0);
    expect(stopState(hidden)).toEqual({ phase: 'unavailable', reason: 'checking-access' });
    const back = changeStop(hidden, { type: 'availability' }, 0);
    expect(stopState(back)).toBe(phases[phase]);
    const blocked = changeStop(at(phase), { type: 'availability', reason: 'unsupported' }, 0);
    expect(stopState(blocked).phase).toBe(
      phase === 'ready' || phase === 'failed' ? 'unavailable' : phases[phase].phase,
    );
  });
});

/** A small seeded generator keeps a failing sequence repeatable. */
function random(seed: number) {
  let state = seed;
  return (count: number) => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
    return Math.floor((state / 2_147_483_648) * count);
  };
}

/**
 * A tab, its saved records and a server, driven the way the transport drives them: a request is
 * reported when it starts and when it ends, and its end reports what is saved then. The tab has
 * one place for a plain Stop and one for a message that interrupts. One of them can be unresolved.
 * A record stays when its response ends, so it can be about an earlier response than the running one.
 */
function world(seed: number) {
  const pick = random(seed);
  type Response = typeof target;
  type Kept = SavedStop & { readonly response: Response };
  let responses = 1;
  let running: Response | undefined = target;
  let plain: Kept | undefined;
  let message: Kept | undefined;
  let request: { kind: StopStep; withMessage: boolean; target: Response } | undefined;
  /** Accepted commands of this response that this page has heard of, and those that failed. */
  let heard: string[] = [];
  let failed: string[] = [];
  let commands = 0;
  let submissions = 0;
  let secondStops = 0;
  let revision = 1;
  let now = 0;
  let stop = changeStop(noStop, { type: 'response', target: running }, now);
  const report = (event: StopEvent) => {
    stop = changeStop(changeStop(stop, event, now), { type: 'time', at: now }, now);
  };
  const saved = (about = running) =>
    [message, plain].flatMap((record) => (record && record.response === about ? [record] : []));
  const unresolved = () => [message, plain].find((record) => record && record.state !== 'accepted');
  const accepted = () =>
    saved().flatMap((record) => (record.state === 'accepted' ? [record.commandId!] : []));
  const arriving = (commands: readonly string[]) => commands.filter((id) => !failed.includes(id));

  const begin = (kind: StopStep, withMessage = false) => {
    // A message is continued for the response it was sent for.
    const about = withMessage && kind === 'retry' ? message?.response : running;
    if (!about || request) return;
    const event: StopEvent =
      kind === 'check' || kind === 'retry'
        ? { type: 'continued', target: about, action: kind, withMessage }
        : { type: 'pressed', target: about, withMessage, takeover: kind === 'takeover' };
    if (!mayRequestStop(stop, event)) return;
    request = { kind, withMessage, target: about };
    // The tab refuses a plain Stop while a message is unresolved.
    if (kind !== 'check' && (withMessage || message?.state !== 'repeatable')) {
      submissions += 1;
      const first = plain?.response !== about || plain.state === 'accepted';
      if (!withMessage && first && arriving(accepted()).length > 0) secondStops += 1;
      if (!unresolved()) revision += pick(2);
      if (withMessage) message = { response: about, withMessage, revision, state: 'repeatable' };
      else plain = { response: about, revision, state: 'unanswered' };
    }
    report(event);
  };
  const end = () => {
    if (!request) return;
    const { kind, withMessage, target: ended } = request;
    request = undefined;
    const record = withMessage ? message : plain;
    if (record?.response === ended && record.state !== 'accepted') {
      const base = { response: ended, withMessage, revision: record.revision };
      const answer = pick(2) ? 0 : pick(kind === 'check' ? 3 : 4);
      const retryAt = pick(2) ? now + 5 : undefined;
      const next: Kept | undefined = (
        [
          { ...base, state: 'accepted', commandId: `cmd_${String(commands)}` },
          { ...base, state: withMessage ? 'repeatable' : 'unanswered' },
          { ...base, state: 'repeatable', ...(withMessage ? {} : { retryAt }) },
          undefined,
        ] as const
      )[answer];
      if (next?.state === 'accepted') {
        commands += 1;
        if (ended === running) heard.push(next.commandId!);
      }
      if (withMessage) message = next;
      else plain = next;
    }
    report({
      type: 'settled',
      target: ended,
      saved: saved(ended),
      retryAt: pick(4) ? undefined : now + 9,
    });
  };
  const changeResponse = (next: typeof running) => {
    if (next === running) return;
    running = next;
    request = undefined;
    // The end of a response settles its unanswered Stop. A message is still waiting to be sent.
    if (plain && plain.state !== 'accepted') plain = undefined;
    heard = [];
    failed = [];
    report({ type: 'response', target: next });
  };
  const steps: Record<string, () => void> = {
    press: () => {
      if (stopView(stopState(stop)).enabled) begin('press');
    },
    // The desktop can ask at any time.
    takeover: () => begin('takeover'),
    message: () => {
      if (!unresolved()) begin('press', true);
    },
    continueMessage: () => {
      if (message?.state === 'repeatable') begin('retry', true);
    },
    continue: () => {
      const action = stopView(stopState(stop)).next?.action;
      if (action === 'check' || action === 'retry') begin(action);
    },
    end,
    deliver: () => {
      // The page follows one accepted command at a time.
      const followed = currentStop(
        saved().filter(({ state }) => state === 'accepted'),
        stop.undelivered,
      );
      if (!running || followed?.state !== 'accepted') return;
      const commandId = followed.commandId!;
      const results = ['pending', 'delivered', 'unreadable', 'failed', 'failed', 'failed'] as const;
      const result = results[pick(results.length)]!;
      if (result === 'failed' && !failed.includes(commandId)) failed.push(commandId);
      report({ type: 'delivery', target: running, commandId, result, saved: saved() });
    },
    wait: () => {
      now += 10_000;
      report({ type: 'time', at: now });
    },
    reopen: () => {
      // The page forgets everything except the saved records.
      request = undefined;
      heard = accepted();
      failed = [];
      stop = changeStop(noStop, { type: 'response', target: running }, now);
      if (running) report({ type: 'restored', target: running, saved: saved() });
    },
    responseEnds: () => changeResponse(undefined),
    responseStarts: () => {
      responses += 1;
      changeResponse({ turn: String(2 * responses - 1), responseId: `resp_${String(responses)}` });
    },
    access: () =>
      report({
        type: 'availability',
        reason: ([undefined, undefined, 'checking-access', 'checking'] as const)[pick(4)],
      }),
  };
  const often = [
    'press',
    'message',
    'continue',
    'continueMessage',
    'end',
    'end',
    'deliver',
    'deliver',
  ];
  const names = [...Object.keys(steps), ...often, ...often, ...often, ...often];
  return {
    step: () => {
      const name = names[pick(names.length)]!;
      steps[name]!();
      return name;
    },
    look: () => ({
      stop,
      state: stopState(stop),
      plain: plain?.response === running ? plain : undefined,
      message: message?.response === running ? message : undefined,
      older: message && message.response !== running ? message : undefined,
      unresolved: saved().find(({ state }) => state !== 'accepted'),
      accepted: accepted(),
      onItsWay: arriving(heard),
      followable: arriving(accepted()),
      request,
      running,
      submissions,
      secondStops,
      now,
    }),
  };
}

describe('random sequences', () => {
  const seeds = Array.from({ length: 300 }, (_, index) => index + 1);
  const steps = 80;
  /** Runs every sequence. `story` repeats the steps that led to a failure. */
  const everyStep = (
    check: (
      after: ReturnType<ReturnType<typeof world>['look']>,
      story: string,
      step: string,
      before: ReturnType<ReturnType<typeof world>['look']>,
    ) => void,
  ) => {
    for (const seed of seeds) {
      const { step, look } = world(seed);
      const path: string[] = [];
      for (let index = 0; index < steps; index += 1) {
        const before = look();
        const name = step();
        path.push(name);
        check(look(), `seed ${String(seed)}: ${path.join(', ')}`, name, before);
      }
    }
  };

  it('always offers an action, names a reason or has a request on its way', () => {
    everyStep(({ state, request, running }, story) => {
      const { enabled, text, next, inProgress } = stopView(state);
      if (!running) expect(state, story).toEqual({ phase: 'unavailable', reason: 'idle' });
      else expect(enabled || next !== undefined || text !== undefined, story).toBe(true);
      if (inProgress && !next) expect(text, story).toBe('Stopping…');
      if (['sending', 'checking', 'retrying'].includes(state.phase))
        expect(request, story).toBeDefined();
    });
  });

  it('takes a step exactly when it is offered', () => {
    let waits = 0;
    everyStep(({ stop, state, running }, story) => {
      if (!running) return;
      const { enabled, next } = stopView(state);
      expect(mayRequestStop(stop, { type: 'pressed', target: running }), story).toBe(enabled);
      if (next?.action !== 'check' && next?.action !== 'retry') return;
      const step = { type: 'continued', target: running, action: next.action } as const;
      expect(mayRequestStop(stop, step), story).toBe(!next.waiting);
      if (next.waiting) waits += 1;
    });
    expect(waits).toBeGreaterThan(100);
  });

  it('never offers a new Stop while a request is unresolved', () => {
    everyStep(({ state, unresolved }, story) => {
      if (unresolved) expect(['ready', 'failed'], story).not.toContain(state.phase);
    });
  });

  it('never sends a second Stop while one is on its way', () => {
    everyStep(({ secondStops }, story) => expect(secondStops, story).toBe(0));
  });

  it('says that a Stop is on its way exactly as long as one is', () => {
    let two = 0;
    everyStep(({ stop, plain, accepted, onItsWay, followable, request }, story) => {
      const { phase } = stop.request;
      if (accepted.length === 2) two += 1;
      if (onItsWay.length === 0) expect(phase, story).not.toBe('stopping');
      // An unresolved plain Stop was only sent because the message before it had failed.
      const replaced = plain && plain.state !== 'accepted';
      if (followable.length > 0 && !request && !replaced) expect(phase, story).toBe('stopping');
    });
    expect(two).toBeGreaterThan(500);
  });

  it('shows that a plain Stop failed unless a message was sent after it', () => {
    let shown = 0;
    everyStep(({ stop, plain, message, onItsWay, unresolved, request }, story) => {
      if (request || unresolved || onItsWay.length > 0 || plain?.state !== 'accepted') return;
      if (stop.request.phase === 'needs_recovery') return;
      const newer = message && message.revision! > plain.revision!;
      const older = !message || message.revision! < plain.revision!;
      if (older) expect(stop.request, story).toEqual(phases.failed);
      if (newer) expect(stop.request, story).toEqual(phases.ready);
      if (older && message) shown += 1;
    });
    // The sequences reach this rare case.
    expect(shown).toBeGreaterThan(10);
  });

  it('does not take a message for an earlier response as the Stop of this one', () => {
    let seen = 0;
    everyStep(({ stop, older }, story) => {
      if (!older) return;
      seen += 1;
      expect('withMessage' in stop.request && stop.request.withMessage, story).toBe(false);
    });
    expect(seen).toBeGreaterThan(1000);
  });

  it('keeps nothing of a Stop after its response ended', () => {
    everyStep(({ stop }, story, name, before) => {
      if (!name.startsWith('response') || stop.target?.turn === before.stop.target?.turn) return;
      expect(stop.request, story).toEqual(phases.ready);
      expect(stop.undelivered, story).toEqual([]);
    });
  });

  it('is not changed by an event about another response', () => {
    const stranger = { turn: '0', responseId: 'resp_0' };
    const strangers: readonly StopEvent[] = [
      { type: 'pressed', target: stranger },
      { type: 'continued', target: stranger, action: 'retry' },
      { type: 'continued', target: stranger, action: 'check' },
      ...[accepted, unanswered, repeatable, []].flatMap((saved): StopEvent[] => [
        { type: 'restored', target: stranger, saved },
        { type: 'settled', target: stranger, saved, retryAt: 1 },
      ]),
      { type: 'delivery', target: stranger, commandId: 'cmd_0', result: 'failed' },
      // The same turn number in another conversation has another response.
      { type: 'pressed', target: { turn: '1', responseId: 'resp_0' } },
    ];
    everyStep(({ stop, now }, story) => {
      for (const event of strangers) expect(changeStop(stop, event, now), story).toBe(stop);
    });
  });

  it('never submits when a check runs', () => {
    everyStep((after, story, _name, before) => {
      if (before.request?.kind === 'check' && before.request === after.request)
        expect(after.submissions, story).toBe(before.submissions);
      // Only a press or "Try stopping again" can reach a phase that submits.
      if (
        (after.state.phase === 'sending' || after.state.phase === 'retrying') &&
        before.state.phase !== after.state.phase &&
        after.request !== before.request &&
        (after.message ?? after.older)?.state !== 'repeatable'
      )
        expect(after.submissions, story).toBe(before.submissions + 1);
    });
  });
});
