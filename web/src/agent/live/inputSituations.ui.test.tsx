import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { BOOTSTRAP_AGENT, bootstrapSandbox } from '../../test/bootstrap';
import { sandboxFixture } from '../../test/hierarchy';
import { agentTransportJournal } from '../transport/journal';
import { refusal, VIEWER, type Answer, type InputService } from './inputService.fixture';
import {
  openStage,
  type InputScreen,
  type Stage,
  type StageOptions,
} from './inputSituations.fixture';

const build = vi.hoisted(() => ({ refusalRecovery: false }));
vi.mock('../transport/recoveryConfig', () => ({
  replicaRecoveryEnabled: false,
  get inputRefusalRecoveryEnabled() {
    return build.refusalRecovery;
  },
}));

beforeEach(() => {
  sessionStorage.clear();
  build.refusalRecovery = false;
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Why a situation will be different once `input.ts` holds the state of the messages. */
const change = {
  unlocked:
    'A message without a known end no longer locks the composer. "Try again" asks the server and then sends the same request again.',
  refused:
    'The server refused the first attempt, so the message was not sent. It is not "awaiting confirmation", and the text can go out again.',
  remembered: 'After a reload the message still says that it was not sent, and why.',
  keyTaken:
    'The server has another request with this key, so asking again cannot help. The person decides, with a warning.',
  named: 'What is said about a message stands at that message, also when other text is written.',
  settled: 'The conversation shows the message, so nothing about it stays open.',
  statedTime:
    'The time that the server stated is shown and holds the button, as for other messages.',
  olderProtocol:
    'A message on the older protocol has a key and a record too. It is not lost and not sent twice.',
} as const;
type Change = (typeof change)[keyof typeof change];

interface Situation {
  readonly open?: StageOptions;
  /** Built with the recovery of refused messages switched on. */
  readonly refusalRecovery?: boolean;
  readonly arrange?: (stage: Stage) => Promise<unknown>;
  /** What the page shows. Anything left out is as on an idle page. */
  readonly sees: Partial<InputScreen>;
  /** Everything the page sent about messages until then. */
  readonly sent?: readonly string[];
  /** What the Agent has got. A message that is here twice was sent twice. */
  readonly received?: readonly string[];
  /** The send button once other text is written. */
  readonly another: string;
  /** What a page load at this moment shows and sends. */
  readonly reloaded: Partial<InputScreen> & { readonly sends?: readonly string[] };
  /** Each enabled button that acts on a message, and what a press sends. */
  readonly presses?: Readonly<Record<string, readonly string[]>>;
  /** Whether the new state of a message keeps this, or why it changes. */
  readonly next: 'keep' | Change;
}

const idle: InputScreen = {
  box: '',
  editable: true,
  send: 'Send message (disabled)',
  messages: [],
  queue: [],
  actions: [],
  status: [],
  saved: '',
};
const notAdmitted = (heard: Answer['heard']) => ({ admitted: false, heard }) as Answer;
const admittedAnd = (heard: Answer['heard']) => ({ admitted: true, heard }) as Answer;
const noAnswerYet = admittedAnd('nothing');
const answerLost = admittedAnd('connection lost');
const neverArrived = notAdmitted('connection lost');

/** One message meets one answer. */
const answered = (answer: () => Answer) => async (stage: Stage) => {
  stage.service.answers.push(answer());
  await stage.send('Hello');
};
const refused = (status: number, code: string, retryAfter?: number) =>
  answered(() => notAdmitted(refusal(status, code, retryAfter)));

async function whileRunning(stage: Stage) {
  await stage.send('First');
  await stage.start();
}
async function withQueued(stage: Stage) {
  await whileRunning(stage);
  await stage.send('Second');
  await stage.settle(2000);
}
const edited = (answer: () => Answer) => async (stage: Stage) => {
  await withQueued(stage);
  stage.service.state.changes.push(answer());
  await stage.editQueued(1, 'Second, edited');
};
const removed = (answer: () => Answer) => async (stage: Stage) => {
  await withQueued(stage);
  stage.service.state.changes.push(answer());
  await stage.press('Remove queued message 1');
};
const interrupted = (answer: () => Answer) => async (stage: Stage) => {
  await whileRunning(stage);
  await stage.chooseInterrupt();
  stage.service.state.interruptions.push(answer());
  await stage.send('Do this first');
};
const stopRefused = () => notAdmitted(refusal(409, 'response_control_not_admitted'));
const stopped =
  (...answers: readonly (() => Answer)[]) =>
  async (stage: Stage) => {
    await whileRunning(stage);
    stage.service.state.stops.push(...answers.map((answer) => answer()));
    await stage.stop();
  };
const comparison = {
  before: (service: InputService) => {
    const question = service.admitElsewhere('Compare PostgreSQL and SQLite.');
    service.start(question);
    service.finish(question);
  },
};
const suggestion = 'Add explicit comparison criteria and explain the trade-offs.';
const suggested = (answer?: () => Answer) => async (stage: Stage) => {
  if (answer) stage.service.answers.push(answer());
  await stage.press(suggestion);
};
const sandbox = (value: () => InputService['state']['sandbox']) => ({
  before: ({ state }: InputService) => {
    state.sandbox = value();
  },
});
const newAgent = {
  before: ({ state }: InputService) => {
    state.sandbox = bootstrapSandbox();
    state.detail = { ...BOOTSTRAP_AGENT, firstMessage: undefined };
  },
};
const older = { protocol: 'v1' } as const;
const shared = { shared: true } as const;

const situations: Record<string, Situation> = {
  'nothing is written': {},
  'text is written': { arrange: (stage) => stage.type('Hello') },

  // A message to a quiet Agent.
  'a message is on its way': { arrange: answered(() => noAnswerYet) },
  'a message is on its way and other text is written': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.type('Another thought');
    },
  },
  'a message is accepted': { arrange: (stage) => stage.send('Hello') },
  'the Agent works on a message': { arrange: whileRunning },
  'the first message of a new Agent is accepted while its Sandbox starts': {
    open: newAgent,
    arrange: (stage) => stage.send('Hello'),
  },
  'the first message of a new Agent has no answer yet': {
    open: newAgent,
    arrange: answered(() => noAnswerYet),
  },

  'a message follows a finished response': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.finish(0);
      await stage.send('Second');
    },
  },

  // The answer to a message is lost.
  'a message arrived but its answer was lost': { arrange: answered(() => answerLost) },
  'a message never arrived': { arrange: answered(() => neverArrived) },
  'a message never arrived and other text is written': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.type('Another thought');
    },
  },

  // The server refuses a message.
  'refused, invalid text': { arrange: refused(422, 'invalid_response_input') },
  'refused, not admissible': { arrange: refused(409, 'agent_command_not_admissible') },
  'refused, the budget is used up': { arrange: refused(402, 'owner_budget_exhausted') },
  'refused after other text was written': {
    arrange: async (stage) => {
      let answer!: (response: Response) => void;
      stage.service.answers.push(
        notAdmitted(new Promise<Response>((resolve) => (answer = resolve))),
      );
      await stage.send('Hello');
      await stage.type('Another thought');
      answer(refusal(422, 'invalid_response_input'));
      await stage.settle();
    },
  },
  'answered with an admission conflict': {
    arrange: refused(409, 'agent_command_admission_conflict'),
  },
  'answered with a key conflict': { arrange: refused(409, 'agent_command_key_conflict') },
  'the server rolled the message back': {
    arrange: refused(503, 'agent_command_admission_aborted'),
  },
  'a gateway answered instead of the server': {
    arrange: answered(() => notAdmitted(new Response('Bad gateway', { status: 502 }))),
  },
  'the server is unavailable': { arrange: refused(503, 'response_unavailable') },
  'the server has paused new work': { arrange: refused(503, 'admission_paused', 60) },
  'the server is full': { arrange: refused(503, 'session_capacity_unavailable', 60) },
  'the sign-in expired': { arrange: refused(401, 'session_renewal_required') },
  'the account may not send': { arrange: refused(403, 'response_forbidden') },
  'too many requests, with a time': { arrange: refused(429, 'rate_limited', 40) },
  'too many requests, the time has passed': {
    arrange: async (stage) => {
      await refused(429, 'rate_limited', 40)(stage);
      await stage.wait(41_000);
    },
  },
  'too many requests, without a time': { arrange: refused(429, 'rate_limited') },
  'the queue is full, with a time': { arrange: refused(429, 'agent_command_queue_full', 40) },
  'refusal recovery: too many requests, with a time': {
    refusalRecovery: true,
    arrange: refused(429, 'rate_limited', 40),
  },
  'refusal recovery: too many requests, without a time': {
    refusalRecovery: true,
    arrange: refused(429, 'rate_limited'),
  },
  'refusal recovery: the queue is full, with a time': {
    refusalRecovery: true,
    arrange: refused(429, 'agent_command_queue_full', 40),
  },

  // The browser is offline.
  'offline before a message is sent': {
    arrange: async (stage) => {
      await stage.setOffline(true);
      await stage.send('Hello');
    },
  },
  'offline while a message is on its way, then online': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.setOffline(true);
      await stage.wait(5000);
      await stage.setOffline(false);
      await stage.settle(5000);
    },
  },

  // Messages behind a running response.
  'text is written while a response runs': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.type('Second');
    },
  },
  'a message waits behind the response': { arrange: withQueued },
  'two messages wait behind the response': {
    arrange: async (stage) => {
      await withQueued(stage);
      await stage.send('Third');
      await stage.settle(2000);
    },
  },
  'a message behind the response never arrived': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.answers.push(neverArrived);
      await stage.send('Second');
    },
  },
  'a waiting message is edited': {
    arrange: async (stage) => {
      await withQueued(stage);
      await stage.editQueued(1, 'Second, edited');
    },
  },
  'an edit is on its way': { arrange: edited(() => noAnswerYet) },
  'an edit arrived but its answer was lost': { arrange: edited(() => answerLost) },
  'an edit never arrived': { arrange: edited(() => neverArrived) },
  'an edit never arrived and the original message started': {
    arrange: async (stage) => {
      await edited(() => neverArrived)(stage);
      await stage.finish(0);
      await stage.start(1);
    },
  },
  'an edit came too late': {
    arrange: edited(() => notAdmitted(refusal(409, 'queued_input_not_admitted'))),
  },
  'an edit met a conflict': {
    arrange: edited(() => notAdmitted(refusal(409, 'queued_input_conflict'))),
  },
  'an edit met too many requests': {
    arrange: edited(() => notAdmitted(refusal(429, 'rate_limited', 40))),
  },
  'a waiting message is removed': {
    arrange: async (stage) => {
      await withQueued(stage);
      await stage.press('Remove queued message 1');
      await stage.settle(1000);
    },
  },
  'a removal is on its way': { arrange: removed(() => noAnswerYet) },
  'a removal never arrived': { arrange: removed(() => neverArrived) },
  'a removal came too late': {
    arrange: removed(() => notAdmitted(refusal(409, 'queued_response_cancellation_not_admitted'))),
  },
  'a waiting message expired': {
    arrange: async (stage) => {
      await withQueued(stage);
      stage.service.expire(stage.service.admitted[1]!);
      await stage.wait(30_000);
    },
  },

  // Interrupt and send.
  'text is written with Interrupt chosen': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.chooseInterrupt();
      await stage.type('Do this first');
    },
  },
  'interrupt and send is accepted': { arrange: interrupted(() => admittedAnd('receipt')) },
  'interrupt and send has no answer yet': { arrange: interrupted(() => noAnswerYet) },
  'interrupt and send arrived but its answer was lost': { arrange: interrupted(() => answerLost) },
  'interrupt and send never arrived': { arrange: interrupted(() => neverArrived) },
  'interrupt and send never arrived and other text is written': {
    arrange: async (stage) => {
      await interrupted(() => neverArrived)(stage);
      await stage.type('Another thought');
    },
  },
  'interrupt and send never arrived and the response ended': {
    arrange: async (stage) => {
      await interrupted(() => neverArrived)(stage);
      await stage.finish(0);
    },
  },
  'interrupt and send lost its answer, but the message runs': {
    arrange: async (stage) => {
      await interrupted(() => answerLost)(stage);
      await stage.finish(0, 'turn_cancelled');
      await stage.start(1);
    },
  },
  'interrupt and send met a newer Agent revision': {
    arrange: interrupted(() => notAdmitted(refusal(409, 'response_interrupt_not_admitted'))),
  },
  'interrupt and send is refused': {
    arrange: interrupted(() => notAdmitted(refusal(422, 'invalid_interrupt_request'))),
  },
  'interrupt and send is refused with a code this page does not list': {
    arrange: interrupted(() => notAdmitted(refusal(422, 'invalid_control_target'))),
  },
  'interrupt and send met too many requests': {
    arrange: interrupted(() => notAdmitted(refusal(429, 'rate_limited', 40))),
  },

  // Stop and an interrupting message for the same response.
  'Stop was refused, then interrupt and send is accepted': {
    arrange: async (stage) => {
      await stopped(stopRefused, stopRefused)(stage);
      await stage.chooseInterrupt();
      await stage.send('Do this first');
    },
  },
  'Stop has no answer yet, then interrupt and send': {
    arrange: async (stage) => {
      await stopped(() => noAnswerYet)(stage);
      await stage.chooseInterrupt();
      await stage.send('Do this first');
    },
  },
  'interrupt and send never arrived, then Stop': {
    arrange: async (stage) => {
      await interrupted(() => neverArrived)(stage);
      await stage.stop();
    },
  },
  'interrupt and send is refused, then Stop': {
    arrange: async (stage) => {
      await interrupted(() => notAdmitted(refusal(422, 'invalid_interrupt_request')))(stage);
      await stage.type('');
      await stage.stop();
    },
  },

  // Saved by a tab of an older version. The page itself no longer steers.
  'a steering message without an answer is saved in the tab': {
    open: {
      before: (service) => {
        service.start(service.admitElsewhere('First'));
        const journal = agentTransportJournal(sessionStorage, VIEWER, 'agt_1');
        journal.select(true);
        journal.retainControl({
          key: 'saved-by-an-older-tab',
          responseId: 'resp_1',
          commandId: null,
          body: {
            turn_sequence: 1,
            expected_agent_revision: 10,
            command: { type: 'steer', text: 'Also check the tests' },
          },
        });
      },
    },
  },

  // An answer to the Agent's last message.
  'an answer is suggested': { open: comparison },
  'an answer is on its way': { open: comparison, arrange: suggested(() => noAnswerYet) },
  'an answer is accepted': { open: comparison, arrange: suggested() },
  'an answer never arrived': { open: comparison, arrange: suggested(() => neverArrived) },
  'an answer is refused': {
    open: comparison,
    arrange: suggested(() => notAdmitted(refusal(422, 'invalid_response_input'))),
  },
  'an answer comes after the conversation moved on': {
    open: comparison,
    arrange: suggested(() => notAdmitted(refusal(409, 'agent_command_not_admissible'))),
  },
  'an answer never arrived and a draft is written': {
    open: comparison,
    arrange: async (stage) => {
      await stage.type('My own words');
      await suggested(() => neverArrived)(stage);
    },
  },

  // Other tabs.
  'a message from another tab waits': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.admitElsewhere('From another tab');
      await stage.wait(30_000);
    },
  },
  'a message from another tab starts while one is on its way': {
    arrange: async (stage) => {
      stage.service.admitElsewhere('From another tab');
      await answered(() => noAnswerYet)(stage);
      await stage.start(0);
    },
  },

  'two tabs send the same text and the first message starts': {
    arrange: async (stage) => {
      await stage.send('Hello');
      stage.service.admitElsewhere('Hello');
      await stage.start(0);
    },
  },
  'two tabs send the same text and the one of this tab never arrived': {
    arrange: async (stage) => {
      stage.service.admitElsewhere('Hello');
      await answered(() => neverArrived)(stage);
      await stage.start(0);
    },
  },

  // Another Agent.
  'back from another Agent, a message was on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
  },
  'back from another Agent, a message never arrived': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
  },
  'back from another Agent, a message was refused': {
    arrange: async (stage) => {
      await refused(422, 'invalid_response_input')(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
  },
  'on another Agent while a message is on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.open('agt_2');
    },
  },

  // The Sandbox.
  'the Sandbox is paused': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: (stage) => stage.type('Hello'),
  },
  'the Sandbox is paused and a message is accepted': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: (stage) => stage.send('Hello'),
  },
  'the Sandbox is paused and a message never arrived': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: answered(() => neverArrived),
  },
  'the Sandbox is being prepared': {
    open: sandbox(() => sandboxFixture('provisioning')),
    arrange: (stage) => stage.type('Hello'),
  },

  // Access.
  'access is being checked, a draft is written': {
    arrange: async (stage) => {
      await stage.type('Hello');
      await stage.setAccess('checking');
    },
  },
  'access is being rechecked, a draft is written': {
    arrange: async (stage) => {
      await stage.type('Hello');
      await stage.setAccess('rechecking');
    },
  },
  'access is being rechecked while a message is on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.setAccess('rechecking');
    },
  },
  'access is confirmed again, a message was on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.setAccess('rechecking');
      await stage.setAccess('granted');
    },
  },
  'access is confirmed again, a message was refused': {
    arrange: async (stage) => {
      await refused(422, 'invalid_response_input')(stage);
      await stage.setAccess('rechecking');
      await stage.setAccess('granted');
    },
  },
  'access is withdrawn while a message is unconfirmed': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.setAccess('withdrawn');
    },
  },
  'somebody else reads the conversation': {
    open: {
      before: (service) => {
        service.state.owner = 'someone-else';
        service.start(service.admitElsewhere('First'));
      },
    },
  },

  // The older protocol, which open tabs keep.
  'older protocol: a message is accepted': { open: older, arrange: (stage) => stage.send('Hello') },
  'older protocol: a message is on its way': { open: older, arrange: answered(() => noAnswerYet) },
  'older protocol: a message arrived but its answer was lost': {
    open: older,
    arrange: answered(() => answerLost),
  },
  'older protocol: refused, not admissible': {
    open: older,
    arrange: refused(409, 'agent_not_ready'),
  },
  'older protocol: too many requests': { open: older, arrange: refused(429, 'rate_limited', 40) },
  'older protocol: offline before a message is sent': {
    open: older,
    arrange: async (stage) => {
      await stage.setOffline(true);
      await stage.send('Hello');
    },
  },
  'older protocol: back from another Agent, a message was on its way': {
    open: older,
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
  },
  'older protocol: an answer never arrived': {
    open: { ...older, ...comparison },
    arrange: suggested(() => neverArrived),
  },

  // The page of an Agent that somebody shared.
  'shared Agent: a message is accepted': { open: shared, arrange: (stage) => stage.send('Hello') },
  'shared Agent: a message is on its way': { open: shared, arrange: answered(() => noAnswerYet) },
  'shared Agent: a message arrived but its answer was lost': {
    open: shared,
    arrange: answered(() => answerLost),
  },
  'shared Agent: a message arrived, its answer was lost, and the text is corrected': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      await stage.send('Hello!');
    },
  },
  'shared Agent: a message arrived, its answer was lost, and it is written again after a reload': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      await stage.reload();
      await stage.send('Hello');
    },
  },
  'shared Agent: a message ran, its answer was lost, and the same text is meant once more': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      await stage.start(0);
      await stage.finish(0);
      await stage.send('Hello');
    },
  },
  'shared Agent: a message never arrived': { open: shared, arrange: answered(() => neverArrived) },
  'shared Agent: refused, invalid text': {
    open: shared,
    arrange: refused(422, 'invalid_agent_request'),
  },
  'shared Agent: too many requests, with a time': {
    open: shared,
    arrange: refused(429, 'rate_limited', 40),
  },
  'shared Agent: the server has paused new work': {
    open: shared,
    arrange: refused(503, 'admission_paused', 60),
  },
};

/** Buttons that act on a message. Copying, dismissing and opening an editor send nothing. */
const acts = (label: string) =>
  label !== 'absent' && !/\(disabled\)$|^(Copy|Dismiss|Edit queued|Stop)/.test(label);

describe.each(Object.entries(situations))('%s', (_, situation) => {
  const { open, arrange, sees, sent = [], received = [], another, presses = {} } = situation;
  const { sends = [], ...afterReload } = situation.reloaded;

  async function reach() {
    build.refusalRecovery = situation.refusalRecovery === true;
    const stage = await openStage(open);
    onTestFinished(stage.close);
    await arrange?.(stage);
    return stage;
  }

  it('shows and sends', async () => {
    const stage = await reach();
    const seen = stage.screen();
    expect(seen).toEqual({ ...idle, ...sees });
    expect(stage.sent()).toEqual(sent);
    expect(stage.service.received()).toEqual(received);
    expect([seen.send, ...seen.actions].filter(acts)).toEqual(Object.keys(presses));
    if (!seen.editable) return expect(another).toBe('-');
    await stage.type('Something else');
    expect(stage.screen().send).toBe(another);
  });

  it('after a reload', async () => {
    const stage = await reach();
    const before = stage.service.requests.length;
    await stage.reload();
    expect(stage.screen()).toEqual({ ...idle, ...afterReload });
    expect(stage.sent(before)).toEqual(sends);
  });

  for (const [label, requests] of Object.entries(presses))
    it(`"${label}" is pressed`, async () => {
      const stage = await reach();
      const before = stage.service.requests.length;
      await stage.press(label);
      expect(stage.sent(before)).toEqual(requests);
    });
});
