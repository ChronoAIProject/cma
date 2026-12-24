import { describe, expect, it } from 'vitest';
import {
  changeStop,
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
const recovery = { phase: 'needs_recovery', withMessage: false, retryAt: undefined } as const;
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

const accepted: SavedStop = { state: 'accepted', commandId: 'cmd_a' };
const unanswered: SavedStop = { state: 'unanswered' };
const repeatable: SavedStop = { state: 'repeatable' };

interface Row {
  readonly event: StopEvent;
  readonly now?: number;
  /** The phase after the event. A phase that is not listed stays exactly as it is. */
  readonly changes: Partial<Record<Phase, Phase>>;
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
  },
  'the delivery of another command failed': {
    event: { type: 'delivery', target, commandId: 'cmd_b', result: 'failed' },
    changes: {},
  },
  'just under 30 seconds passed': {
    event: { type: 'time' },
    now: STOP_OVERDUE_MS - 1,
    changes: {},
  },
  '30 seconds passed': {
    event: { type: 'time' },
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
  ...(phase === 'failed' ? { undelivered: 'cmd_a' } : {}),
});

describe('every phase and every event', () => {
  for (const [name, { event, now = 0, changes }] of Object.entries(table))
    it.each(allPhases)(`${name}: %s`, (phase) => {
      const before = at(phase);
      const after = changeStop(before, event, now);
      const expected = changes[phase];
      if (expected === undefined || (expected === phase && event.type !== 'response'))
        expect(after).toBe(before);
      else expect(after.request).toEqual(phases[expected]);
    });

  it('knows a response by its turn until the response has an identity', () => {
    const early = changeStop(noStop, { type: 'response', target: { turn: '1' } }, 0);
    const pressed = changeStop(early, { type: 'pressed', target: { turn: '1' } }, 0);
    const bound = changeStop(pressed, { type: 'response', target }, 0);
    expect(bound).toEqual({ target, blocked: undefined, request: phases.sending });
    expect(changeStop(bound, { type: 'response', target: { turn: '1' } }, 0)).toBe(bound);
  });

  it('follows the later of two waits, also when nothing was saved', () => {
    const settle = (saved: SavedStop | undefined, retryAt?: number) =>
      changeStop(at('sending'), { type: 'settled', target, saved, retryAt }, 0).request;
    expect(settle({ state: 'repeatable', retryAt: 40 }, 90)).toMatchObject({ retryAt: 90 });
    expect(settle({ state: 'repeatable', retryAt: 90 }, 40)).toMatchObject({ retryAt: 90 });
    expect(settle({ state: 'unanswered' }, 40)).toMatchObject({ action: 'check', retryAt: 40 });
    expect(settle(undefined, 40)).toEqual({
      ...recovery,
      action: 'retry',
      retryAt: 40,
    });
  });

  it('never repeats a wait for a message that carries the Stop', () => {
    const sent = changeStop(at('ready'), { type: 'pressed', target, withMessage: true }, 0);
    const saved = { ...accepted, withMessage: true };
    const waiting = changeStop(sent, { type: 'settled', target, saved }, 0);
    expect(changeStop(waiting, { type: 'time' }, 10 * STOP_OVERDUE_MS)).toBe(waiting);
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
      { type: 'settled', target, saved: { state: 'accepted', commandId: 'cmd_b' } },
      50,
    );
    expect(second.request).toEqual({ ...stopping, commandId: 'cmd_b', since: 50 });
    // The page opens again with the record of the command that never arrived.
    expect(changeStop(at('failed'), { type: 'restored', target, saved: accepted }, 50)).toEqual(
      at('failed'),
    );
  });
});

describe('a Stop of the older protocol, which names no command', () => {
  const early = { turn: '1' };
  const accept = (now: number, stop = changeStop(noStop, { type: 'response', target: early }, 0)) =>
    changeStop(
      changeStop(stop, { type: 'pressed', target: early }, now),
      { type: 'settled', target: early, saved: { state: 'accepted' } },
      now,
    );
  const late = changeStop(accept(0), { type: 'time' }, STOP_OVERDUE_MS);

  it('can be asked again only after 30 seconds', () => {
    const waiting = accept(0);
    expect(changeStop(waiting, { type: 'pressed', target: early }, 1)).toBe(waiting);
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
 * A tab, its saved record and a server, driven the way the transport drives them: a request
 * is reported when it starts and when it ends, and its end reports what is saved then.
 */
function world(seed: number) {
  const pick = random(seed);
  const responses = [target, other, { turn: '5', responseId: 'resp_3' }];
  let running: (typeof responses)[number] | undefined = responses[0];
  let saved: SavedStop | undefined;
  let request: { kind: 'press' | 'check' | 'retry'; target: typeof target } | undefined;
  let commands = 0;
  let submissions = 0;
  let now = 0;
  let stop = changeStop(noStop, { type: 'response', target: running }, now);
  const report = (event: StopEvent) => {
    stop = changeStop(stop, event, now);
  };
  const begin = (kind: 'press' | 'check' | 'retry') => {
    if (!running) return;
    request = { kind, target: running };
    if (kind !== 'check') {
      submissions += 1;
      saved = { state: 'unanswered' };
    }
    report(
      kind === 'press'
        ? { type: 'pressed', target: running }
        : { type: 'continued', target: running, action: kind },
    );
  };
  const end = () => {
    if (!request) return;
    const answers: readonly (SavedStop | undefined)[] = [
      { state: 'accepted', commandId: `cmd_${String(commands)}` },
      { state: 'unanswered' },
      { state: 'repeatable', retryAt: pick(2) ? now + 5 : undefined },
      undefined,
    ];
    const answer = answers[pick(request.kind === 'check' ? 3 : 4)];
    if (answer?.state === 'accepted') commands += 1;
    saved = answer;
    const ended = request.target;
    request = undefined;
    report({ type: 'settled', target: ended, saved, retryAt: pick(4) ? undefined : now + 9 });
  };
  const changeResponse = (next: typeof running) => {
    if (next === running) return;
    running = next;
    request = undefined;
    saved = undefined;
    report({ type: 'response', target: next });
  };
  const steps: Record<string, () => void> = {
    press: () => {
      const state = stopState(stop);
      if (!request && stopView(state).enabled) begin('press');
    },
    continue: () => {
      const action = stopView(stopState(stop)).next?.action;
      if (!request && (action === 'check' || action === 'retry')) begin(action);
    },
    end,
    deliver: () =>
      running &&
      report({
        type: 'delivery',
        target: running,
        commandId: `cmd_${String(Math.max(0, commands - 1 - pick(2)))}`,
        result: (['pending', 'delivered', 'failed', 'unreadable'] as const)[pick(4)]!,
      }),
    wait: () => {
      now += 10_000;
      report({ type: 'time' });
    },
    reopen: () => {
      // The page forgets everything except the saved record.
      request = undefined;
      stop = changeStop(noStop, { type: 'response', target: running }, now);
      if (running) report({ type: 'restored', target: running, saved });
    },
    responseEnds: () => changeResponse(undefined),
    responseStarts: () => changeResponse(responses[pick(responses.length)]),
    access: () =>
      report({
        type: 'availability',
        reason: ([undefined, undefined, 'checking-access', 'checking'] as const)[pick(4)],
      }),
  };
  const names = Object.keys(steps);
  return {
    step: () => {
      const name = names[pick(names.length)]!;
      steps[name]!();
      return name;
    },
    look: () => ({ stop, state: stopState(stop), saved, request, running, submissions, now }),
  };
}

describe('random sequences', () => {
  const seeds = Array.from({ length: 300 }, (_, index) => index + 1);
  const steps = 80;

  it('always offers an action, names a reason or has a request on its way', () => {
    for (const seed of seeds) {
      const { step, look } = world(seed);
      const path: string[] = [];
      for (let index = 0; index < steps; index += 1) {
        path.push(step());
        const { state, request, running } = look();
        const { enabled, text, next, inProgress } = stopView(state);
        const story = `seed ${String(seed)}: ${path.join(', ')}`;
        if (!running) expect(state, story).toEqual({ phase: 'unavailable', reason: 'idle' });
        else expect(enabled || next !== undefined || text !== undefined, story).toBe(true);
        if (inProgress && !next) expect(text, story).toBe('Stopping…');
        if (['sending', 'checking', 'retrying'].includes(state.phase))
          expect(request, story).toBeDefined();
      }
    }
  });

  it('never offers a new Stop while a request is unresolved', () => {
    for (const seed of seeds) {
      const { step, look } = world(seed);
      for (let index = 0; index < steps; index += 1) {
        step();
        const { state, saved } = look();
        if (saved && saved.state !== 'accepted') expect(state.phase).not.toBe('ready');
      }
    }
  });

  it('keeps nothing of a Stop after its response ended', () => {
    for (const seed of seeds) {
      const { step, look } = world(seed);
      for (let index = 0; index < steps; index += 1) {
        const before = look().stop.target;
        const name = step();
        const { stop } = look();
        if (name.startsWith('response') && stop.target?.turn !== before?.turn) {
          expect(stop.request).toEqual({ phase: 'ready' });
          expect(stop.undelivered).toBeUndefined();
        }
      }
    }
  });

  it('is not changed by an event about another response', () => {
    const stranger = { turn: '9', responseId: 'resp_9' };
    const strangers: readonly StopEvent[] = [
      { type: 'pressed', target: stranger },
      { type: 'continued', target: stranger, action: 'retry' },
      { type: 'continued', target: stranger, action: 'check' },
      ...[accepted, unanswered, repeatable, undefined].flatMap((saved): StopEvent[] => [
        { type: 'restored', target: stranger, saved },
        { type: 'settled', target: stranger, saved, retryAt: 1 },
      ]),
      { type: 'delivery', target: stranger, commandId: 'cmd_0', result: 'failed' },
      // The same turn number in another conversation has another response.
      { type: 'pressed', target: { turn: '1', responseId: 'resp_9' } },
    ];
    for (const seed of seeds) {
      const { step, look } = world(seed);
      for (let index = 0; index < steps; index += 1) {
        step();
        const { stop, now } = look();
        for (const event of strangers) expect(changeStop(stop, event, now)).toBe(stop);
      }
    }
  });

  it('never submits when a check runs', () => {
    for (const seed of seeds) {
      const { step, look } = world(seed);
      for (let index = 0; index < steps; index += 1) {
        const before = look();
        step();
        const after = look();
        if (before.request?.kind === 'check' && before.request === after.request)
          expect(after.submissions).toBe(before.submissions);
        // Only a press or "Try stopping again" can reach a phase that submits.
        if (after.state.phase === 'sending' || after.state.phase === 'retrying')
          if (before.state.phase !== after.state.phase && after.request !== before.request)
            expect(after.submissions).toBe(before.submissions + 1);
      }
    }
  });
});
