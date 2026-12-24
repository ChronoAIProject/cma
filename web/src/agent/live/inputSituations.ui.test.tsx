import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { connectionClient } from '../../connections/client';
import { AGENT_DETAIL } from '../../test/agent';
import { BOOTSTRAP_AGENT, bootstrapSandbox } from '../../test/bootstrap';
import { sandboxFixture } from '../../test/hierarchy';
import { retrySentence } from '../../vocabulary/limits';
import { agentTransportJournal } from '../transport/journal';
import {
  refusal,
  STARTED_AT,
  VIEWER,
  type Answer,
  type InputService,
} from './inputService.fixture';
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

let opened: Stage | undefined;
beforeEach(() => {
  sessionStorage.clear();
  build.refusalRecovery = false;
});
afterEach(() => {
  opened?.close();
  opened = undefined;
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Why a situation will be different once `input.ts` holds the state of the messages. */
const change = {
  unlocked:
    'A message without a known end no longer locks the composer. "Try again" asks the server and then sends the same request again.',
  olderSteering:
    'The composer is free. An older version saved this message without its position, so it is never sent again, and the person decides what to do with the text.',
  refused:
    'The server refused the first attempt, so the message was not sent. It is not "awaiting confirmation", and the text can go out again.',
  remembered: 'After a reload the message still says that it was not sent, and why.',
  keyTaken:
    'The server has another request with this key, so asking again cannot help. The person decides, with a warning.',
  settled: 'The conversation shows the message, so nothing about it stays open.',
  statedTime:
    'The time that the server stated is shown and holds the button, as for other messages.',
  olderProtocol:
    'A message on the older protocol has a key and a record too. It is not lost and not sent twice.',
  stop: 'Only the first request of a Stop holds the message input. After it, "Interrupt" sends the cancel and the message in one request.',
  removed:
    'A removed message leaves the conversation at once. Today it stays there as "Queued" until a reload if another message waits.',
  editOver:
    'The message has ended, so its edit cannot be sent any more. The page says what became of the message and keeps the text of the edit.',
  forgotten:
    'The server does not know the message any more, so asking again cannot help. The page says that it could not be confirmed, and the person decides what to do with the text.',
  notApplied: 'The server refused the removal, so the page says that the message was not removed.',
  runsNext:
    'A message that runs next stands in the conversation as "Sent", also after a reload. While it cannot run, it stands in the list, where it can be edited and removed.',
  checkedFirst:
    'Nothing was sent yet, so the text stays in the box while the connections are checked.',
  accountUnread:
    'The message says that it was not sent, and why. The next press sends it, and a reload keeps the notice.',
  stopApart: 'Stop does not cut off a message that is on its way, so nobody has to look it up.',
  removedElsewhere:
    'A message of this tab that somebody else took out of the list says so, and its text can go back into the box.',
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
async function withTwoQueued(stage: Stage) {
  await withQueued(stage);
  await stage.send('Third');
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
/** The second message leaves the queue, and every question about it gets this answer. */
const withoutStatus = (answer: () => Response) => async (stage: Stage) => {
  await withQueued(stage);
  stage.service.expire(stage.service.admitted[1]!);
  stage.service.state.status = () => Promise.resolve(answer());
  await stage.wait(60_000);
};
const interrupted = (answer: () => Answer) => async (stage: Stage) => {
  await whileRunning(stage);
  await stage.chooseInterrupt();
  stage.service.state.interruptions.push(answer());
  await stage.send('Do this first');
};
const tooLong =
  'The Agent can’t take this message. It may be too long. Change it, then send it again.';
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
/** The Sandbox as the server reports it while it starts for a message, and after that has failed. */
function starting() {
  const operationId = 'sbx_1:command-revival:5';
  const operation = { opId: operationId, opKind: 'revive_sandbox', phase: 'executing' } as const;
  const { lifecycle, ...rest } = sandboxFixture('reviving');
  return { ...rest, lifecycle: { ...lifecycle!, operation } };
}
function startFailed() {
  const { lifecycle, ...rest } = sandboxFixture('paused');
  const result = {
    state: 'failed',
    code: 'sandbox_revive_timeout',
    operationId: 'sbx_1:command-revival:5',
    continuing: false,
    actions: ['observe'],
  } as const;
  return { ...rest, lifecycle: { ...lifecycle!, result } };
}
/** A message waits while the Sandbox goes through these states, each for long enough to be seen. */
const startingWith =
  (...states: readonly (() => InputService['state']['sandbox'])[]) =>
  async (stage: Stage) => {
    await stage.send('Hello');
    for (const [step, next] of states.entries()) {
      stage.service.state.sandbox = { ...next(), revision: 6 + step };
      await stage.wait(4000);
    }
  };
const older = { protocol: 'v1' } as const;
const shared = { shared: true } as const;

// Longer texts of the page.
const unreached = 'CMA could not be reached. Check your connection, then try again.';
const locked =
  'We can’t confirm this message arrivedYour message is awaiting confirmation. Recover it before sending another message.This doesn’t mean it failed. Recovery may send the same request again.';
const interruptionLocked = 'We couldn’t confirm your new message. Your draft is saved.Try again';
const editUnconfirmed = "We couldn't confirm that this message was edited. (quiet)";
const after = (seconds: number) => retrySentence(STARTED_AT + seconds * 1000);

const situations: Record<string, Situation> = {
  'nothing is written': {
    sees: {},
    another: 'Send message',
    reloaded: {},
    next: 'keep',
  },
  'text is written': {
    arrange: (stage) => stage.type('Hello'),
    sees: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-1'] },
    next: 'keep',
  },

  // A message to a quiet Agent.
  'a message is on its way': {
    arrange: answered(() => noAnswerYet),
    sees: { messages: ['Hello: Sending…'], saved: 'Hello' },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message (disabled)',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      sends: ['look up key-1'],
    },
    next: 'keep',
  },
  'a message is on its way and other text is written': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.type('Another thought');
    },
    sees: { box: 'Another thought', messages: ['Hello: Sending…'], saved: 'Another thought' },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Another thought',
      send: 'Send message',
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      saved: 'Another thought',
      sends: ['look up key-1'],
    },
    next: 'keep',
  },
  'a message is accepted': {
    arrange: (stage) => stage.send('Hello'),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },
  'the Agent works on a message': {
    arrange: whileRunning,
    sees: { send: 'Stop response', messages: ['First'] },
    sent: ['send "First", key-1'],
    received: ['First (running)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First'] },
    next: 'keep',
  },
  'the first message of a new Agent is accepted while its Sandbox starts': {
    open: newAgent,
    arrange: (stage) => stage.send('Hello'),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },
  'the first message of a new Agent has no answer yet': {
    open: newAgent,
    arrange: answered(() => noAnswerYet),
    sees: { messages: ['Hello: Sending…'], saved: 'Hello' },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message (disabled)',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      sends: ['look up key-1'],
    },
    next: 'keep',
  },

  'a message follows a finished response': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.finish(0);
      await stage.send('Second');
    },
    sees: { messages: ['First', 'Second: Sent'] },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (completed)', 'Second (queued)'],
    another: 'Send message',
    reloaded: {
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },

  // The answer to a message is lost.
  'a message arrived but its answer was lost': {
    arrange: answered(() => answerLost),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1', 'look up key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },
  'a message never arrived': {
    arrange: answered(() => neverArrived),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [unreached, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },
  'a message never arrived and other text is written': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.type('Another thought');
    },
    sees: {
      box: 'Another thought',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [unreached, locked],
      saved: 'Another thought',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Another thought',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Another thought',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },

  // The server refuses a message.
  'refused, invalid text': {
    arrange: refused(422, 'invalid_response_input'),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['Refused by the fixture'],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: change.remembered,
  },
  'refused, not admissible': {
    arrange: refused(409, 'agent_command_not_admissible'),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['Refused by the fixture'],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: change.remembered,
  },
  'refused, the budget is used up': {
    arrange: refused(402, 'owner_budget_exhausted'),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: [
        'The daily model budget for this account has been used. Try again after the daily budget resets or more budget is available.',
      ],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: change.remembered,
  },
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
    sees: {
      box: 'Another thought',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['Refused by the fixture'],
      saved: 'Another thought',
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Another thought', send: 'Send message', saved: 'Another thought' },
    presses: { 'Send message': ['send "Another thought", key-2'] },
    next: change.remembered,
  },
  'answered with an admission conflict': {
    arrange: refused(409, 'agent_command_admission_conflict'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['Refused by the fixture', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },
  'answered with a key conflict': {
    arrange: refused(422, 'agent_command_key_conflict'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['Refused by the fixture', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.keyTaken,
  },
  'the server rolled the message back': {
    arrange: refused(503, 'agent_command_admission_aborted'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['CMA had a problem on its side. Try again in a moment.', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1', 'send "Hello", key-1'] },
    next: change.unlocked,
  },
  'a gateway answered instead of the server': {
    arrange: answered(() => notAdmitted(new Response('Bad gateway', { status: 502 }))),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['CMA had a problem on its side. Try again in a moment.', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },
  'the server is unavailable': {
    arrange: refused(503, 'response_unavailable'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['CMA had a problem on its side. Try again in a moment.', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },
  'the server has paused new work': {
    arrange: refused(503, 'admission_paused', 60),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [
        `CMA has paused new work. Work that is already running continues. ${after(60)}`,
        locked,
      ],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.refused,
  },
  'the server is full': {
    arrange: refused(503, 'session_capacity_unavailable', 60),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [`Too many Agents are working at the same time. ${after(60)}`, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.refused,
  },
  'the sign-in expired': {
    arrange: refused(401, 'session_renewal_required'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['Your sign-in has expired. Reload the page to sign in again.', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.refused,
  },
  'the account may not send': {
    arrange: refused(403, 'response_forbidden'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['You do not have access to this Agent.', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.refused,
  },
  'too many requests, with a time': {
    arrange: refused(429, 'rate_limited', 40),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request (disabled)', 'Copy message'],
      status: [`Too many requests in a short time. ${after(40)}`, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request (disabled)', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    next: change.refused,
  },
  'too many requests, the time has passed': {
    arrange: async (stage) => {
      await refused(429, 'rate_limited', 40)(stage);
      await stage.wait(41_000);
    },
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [`Too many requests in a short time. ${after(40)}`, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1', 'send "Hello", key-1'] },
    next: change.refused,
  },
  'too many requests, without a time': {
    arrange: refused(429, 'rate_limited'),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: ['Too many requests in a short time. Wait a moment, then try again.', locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1', 'send "Hello", key-1'] },
    next: change.refused,
  },
  'the queue is full, with a time': {
    arrange: refused(429, 'agent_command_queue_full', 40),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request (disabled)', 'Copy message'],
      status: [`The Agent request queue is full. ${after(40)}`, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request (disabled)', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    next: change.refused,
  },
  'refusal recovery: too many requests, with a time': {
    refusalRecovery: true,
    arrange: refused(429, 'rate_limited', 40),
    sees: {
      box: 'Hello',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: [`Too many requests in a short time. ${after(40)}`],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: { box: 'Hello', saved: 'Hello' },
    next: change.remembered,
  },
  'refusal recovery: too many requests, without a time': {
    refusalRecovery: true,
    arrange: refused(429, 'rate_limited'),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['Too many requests in a short time. Wait a moment, then try again.'],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: change.remembered,
  },
  'refusal recovery: the queue is full, with a time': {
    refusalRecovery: true,
    arrange: refused(429, 'agent_command_queue_full', 40),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request (disabled)', 'Copy message'],
      status: [`The Agent request queue is full. ${after(40)}`, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request (disabled)', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    next: change.refused,
  },

  // The browser is offline.
  'offline before a message is sent': {
    arrange: async (stage) => {
      await stage.setOffline(true);
      await stage.send('Hello');
    },
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['The request was interrupted. Check the current status and try again.'],
      saved: 'Hello',
    },
    another: 'Send message',
    reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    presses: { 'Send message': [] },
    next: change.remembered,
  },
  'offline while a message is on its way, then online': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.setOffline(true);
      await stage.wait(5000);
      await stage.setOffline(false);
      await stage.settle(5000);
    },
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [unreached, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },

  // Messages behind a running response.
  'text is written while a response runs': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.type('Second');
    },
    sees: { box: 'Second', send: 'Queue message', messages: ['First'], saved: 'Second' },
    sent: ['send "First", key-1'],
    received: ['First (running)'],
    another: 'Queue message',
    reloaded: { box: 'Second', send: 'Queue message', messages: ['First'], saved: 'Second' },
    presses: { 'Queue message': ['send "Second", key-2'] },
    next: 'keep',
  },
  'a message waits behind the response': {
    arrange: withQueued,
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-3'] },
    next: 'keep',
  },
  'two messages wait behind the response': {
    arrange: withTwoQueued,
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second', 'Third'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1',
        'Edit queued message content',
        'Remove queued message 2',
      ],
    },
    sent: ['send "First", key-1', 'send "Second", key-2', 'send "Third", key-3'],
    received: ['First (running)', 'Second (queued)', 'Third (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second', 'Third'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1',
        'Edit queued message content',
        'Remove queued message 2',
      ],
    },
    presses: {
      'Remove queued message 1': ['remove message 2, key-4'],
      'Remove queued message 2': ['remove message 3, key-4'],
    },
    next: 'keep',
  },
  'the first of two waiting messages is removed': {
    arrange: async (stage) => {
      await withTwoQueued(stage);
      await stage.press('Remove queued message 1');
      await stage.wait(60_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First', 'Second: Queued'],
      queue: ['Third'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'send "Third", key-3',
      'remove message 2, key-4',
    ],
    received: ['First (running)', 'Second (cancelled)', 'Third (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Third'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 3, key-5'] },
    next: change.removed,
  },
  'a message behind the response never arrived': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.answers.push(neverArrived);
      await stage.send('Second');
    },
    sees: {
      box: 'Second',
      send: 'Queue message (disabled)',
      messages: ['First', 'Second: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [unreached, locked],
      saved: 'Second',
    },
    sent: ['send "First", key-1', 'send "Second", key-2', 'look up key-2'],
    received: ['First (running)'],
    another: 'Queue message (disabled)',
    reloaded: {
      box: 'Second',
      send: 'Queue message (disabled)',
      messages: ['First', 'Second: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Second',
      sends: ['look up key-2'],
    },
    presses: { 'Recover pending request': ['look up key-2'] },
    next: change.unlocked,
  },
  'a waiting message is edited': {
    arrange: async (stage) => {
      await withQueued(stage);
      await stage.editQueued(1, 'Second, edited');
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, edited'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second, edited (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, edited'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    next: 'keep',
  },
  'an edit is on its way': {
    arrange: edited(() => noAnswerYet),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Cancel (disabled)'],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second, edited (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, edited'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    next: 'keep',
  },
  'an edit arrived but its answer was lost': {
    arrange: edited(() => answerLost),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, edited'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second, edited (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, edited'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    next: 'keep',
  },
  'an edit never arrived': {
    arrange: edited(() => neverArrived),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    next: 'keep',
  },
  'an edit never arrived and the original message started': {
    arrange: async (stage) => {
      await edited(() => neverArrived)(stage);
      await stage.finish(0);
      await stage.start(1);
    },
    sees: {
      send: 'Stop response',
      messages: ['First', 'Second'],
      actions: ['Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (completed)', 'Second (running)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First', 'Second'],
      actions: ['Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    next: change.settled,
  },
  'an edit came too late': {
    arrange: edited(() => notAdmitted(refusal(409, 'queued_input_not_admitted'))),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1',
        'Copy edit',
        'Dismiss draft',
      ],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1',
        'Copy edit',
        'Dismiss draft',
      ],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    next: 'keep',
  },
  'an edit met a conflict': {
    arrange: edited(() => notAdmitted(refusal(409, 'queued_input_conflict'))),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    next: 'keep',
  },
  'an edit met too many requests': {
    arrange: edited(() => notAdmitted(refusal(429, 'rate_limited', 40))),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    next: change.statedTime,
  },
  'a waiting message is removed': {
    arrange: async (stage) => {
      await withQueued(stage);
      await stage.press('Remove queued message 1');
      await stage.settle(1000);
    },
    sees: { send: 'Stop response', messages: ['First'] },
    sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
    received: ['First (running)', 'Second (cancelled)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First'] },
    next: 'keep',
  },
  'a removal is on its way': {
    arrange: removed(() => noAnswerYet),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1 (disabled)'],
    },
    sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
    received: ['First (running)', 'Second (cancelled)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First'] },
    next: 'keep',
  },
  'a removal never arrived': {
    arrange: removed(() => neverArrived),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1 (disabled)',
        'Retry removal',
      ],
      status: ["We couldn't confirm that this message was removed. It may still be sent."],
    },
    sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1 (disabled)',
        'Retry removal',
      ],
      status: ["We couldn't confirm that this message was removed. It may still be sent."],
    },
    presses: { 'Retry removal': ['remove message 2, key-3'] },
    next: 'keep',
  },
  'a removal came too late': {
    arrange: removed(() => notAdmitted(refusal(409, 'queued_response_cancellation_not_admitted'))),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      status: ["We couldn't confirm that this message was removed. It may still be sent."],
    },
    sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    next: change.notApplied,
  },
  'a waiting message expired': {
    arrange: async (stage) => {
      await withQueued(stage);
      stage.service.expire(stage.service.admitted[1]!);
      await stage.wait(30_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: [
        'SecondExpired before startingRestore to draftCopy messageNothing will be sent until you choose Send.',
      ],
      actions: ['Restore to draft', 'Copy message'],
    },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (running)', 'Second (expired)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: [
        'SecondExpired before startingRestore to draftCopy messageNothing will be sent until you choose Send.',
      ],
      actions: ['Restore to draft', 'Copy message'],
    },
    presses: { 'Restore to draft': [] },
    next: 'keep',
  },

  'an edit has no known answer and the message expired': {
    arrange: async (stage) => {
      await edited(() => answerLost)(stage);
      stage.service.expire(stage.service.admitted[1]!);
      await stage.wait(60_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second, edited (expired)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Copy edit', 'Retry edit'],
      status: [editUnconfirmed],
    },
    presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    next: change.editOver,
  },
  'the run of a message is lost': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.lose(stage.service.admitted[0]!);
      await stage.wait(60_000);
    },
    sees: {
      messages: ['First'],
      queue: [
        'FirstMessage execution could not be confirmed. Review the conversation before trying again.',
      ],
    },
    sent: ['send "First", key-1'],
    received: ['First (lost)'],
    another: 'Send message',
    reloaded: {
      messages: ['First'],
      queue: [
        'FirstMessage execution could not be confirmed. Review the conversation before trying again.',
      ],
    },
    next: 'keep',
  },

  // The server stopped with a message that it had handed to the Agent, until somebody looks at it.
  'a message that runs needs a review': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.park(stage.service.admitted[0]!);
      await stage.wait(60_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['FirstNeeds review'],
      actions: ['Refresh status'],
    },
    sent: ['send "First", key-1'],
    received: ['First (parked)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['FirstNeeds review'],
      actions: ['Refresh status'],
    },
    presses: { 'Refresh status': [] },
    next: 'keep',
  },
  'a message needs a review before the conversation shows it': {
    arrange: async (stage) => {
      await stage.send('Hello');
      stage.service.park(stage.service.admitted[0]!);
      await stage.wait(60_000);
    },
    sees: { queue: ['HelloNeeds review'], actions: ['Refresh status'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (parked)'],
    another: 'Send message',
    reloaded: { queue: ['HelloNeeds review'], actions: ['Refresh status'] },
    presses: { 'Refresh status': [] },
    next: 'keep',
  },
  'a message from another tab needs a review': {
    open: {
      before: (service) => service.park(service.admitElsewhere('From another tab')),
    },
    sees: { queue: ['Previously submitted messageNeeds review'], actions: ['Refresh status'] },
    received: ['From another tab (parked)'],
    another: 'Send message',
    reloaded: {
      queue: ['Previously submitted messageNeeds review'],
      actions: ['Refresh status'],
    },
    presses: { 'Refresh status': [] },
    next: 'keep',
  },

  // The status of a message that waits no longer cannot be read.
  'the status of a message cannot be read': {
    arrange: withoutStatus(() => refusal(503, 'response_unavailable')),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['SecondMessage status could not be confirmed. Refresh status.'],
      actions: ['Refresh status'],
    },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (running)', 'Second (expired)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['SecondMessage status could not be confirmed. Refresh status.'],
      actions: ['Refresh status'],
    },
    presses: { 'Refresh status': [] },
    next: 'keep',
  },
  'the server does not know a message any more': {
    arrange: withoutStatus(() => refusal(404, 'response_not_found')),
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['SecondMessage status could not be confirmed. Refresh status.'],
      actions: ['Refresh status'],
    },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (running)', 'Second (expired)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['SecondMessage status could not be confirmed. Refresh status.'],
      actions: ['Refresh status'],
    },
    presses: { 'Refresh status': [] },
    next: change.forgotten,
  },

  // Interrupt and send.
  'text is written with Interrupt chosen': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.chooseInterrupt();
      await stage.type('Do this first');
    },
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message',
      messages: ['First'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1'],
    received: ['First (running)'],
    another: 'Interrupt with message',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message',
      messages: ['First'],
      saved: 'Do this first',
    },
    presses: { 'Interrupt with message': ['stop response 1 and send "Do this first", key-2'] },
    next: 'keep',
  },
  'interrupt and send is accepted': {
    arrange: interrupted(() => admittedAnd('receipt')),
    sees: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Sent'] },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)', 'Do this first (queued)'],
    another: 'Interrupt with message',
    reloaded: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Sent'] },
    next: 'keep',
  },
  'interrupt and send has no answer yet': {
    arrange: interrupted(() => noAnswerYet),
    sees: {
      send: 'Stopping response (disabled)',
      messages: ['First', 'Do this first: Sending…'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)', 'Do this first (queued)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      queue: ['Do this first'],
      actions: ['Try again', 'Edit queued message content', 'Remove queued message 1'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    next: change.unlocked,
  },
  'interrupt and send arrived but its answer was lost': {
    arrange: interrupted(() => answerLost),
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)', 'Do this first (queued)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      queue: ['Do this first'],
      actions: ['Try again', 'Edit queued message content', 'Remove queued message 1'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.unlocked,
  },
  'interrupt and send never arrived': {
    arrange: interrupted(() => neverArrived),
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.unlocked,
  },
  'interrupt and send never arrived and other text is written': {
    arrange: async (stage) => {
      await interrupted(() => neverArrived)(stage);
      await stage.type('Another thought');
    },
    sees: {
      box: 'Another thought',
      send: 'Interrupt with message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Another thought',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Another thought',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Another thought',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.unlocked,
  },
  'interrupt and send never arrived and the response ended': {
    arrange: async (stage) => {
      await interrupted(() => neverArrived)(stage);
      await stage.finish(0);
    },
    sees: {
      box: 'Do this first',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (completed)'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Do this first',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked],
      saved: 'Do this first',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.unlocked,
  },
  'interrupt and send lost its answer, but the message runs': {
    arrange: async (stage) => {
      await interrupted(() => answerLost)(stage);
      await stage.finish(0, 'turn_cancelled');
      await stage.start(1);
    },
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First', 'Do this first'],
      actions: ['Try again'],
      status: [interruptionLocked],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (completed)', 'Do this first (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first'],
      actions: ['Try again'],
      status: [interruptionLocked],
      saved: 'Do this first',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.settled,
  },
  'interrupt and send met a newer Agent revision': {
    arrange: interrupted(() => notAdmitted(refusal(409, 'response_interrupt_not_admitted'))),
    sees: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Sent'] },
    sent: [
      'send "First", key-1',
      'stop response 1 and send "Do this first", key-2',
      'stop response 1 and send "Do this first", key-3',
    ],
    received: ['First (running)', 'Do this first (queued)'],
    another: 'Interrupt with message',
    reloaded: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Sent'] },
    next: 'keep',
  },
  'interrupt and send is refused': {
    arrange: interrupted(() => notAdmitted(refusal(422, 'invalid_interrupt_request'))),
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message',
      messages: ['First', 'Do this first: Not sent'],
      actions: ['Dismiss error'],
      status: ['Your message wasn’t sent. Please try again.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message',
      messages: ['First'],
      saved: 'Do this first',
    },
    presses: { 'Interrupt with message': ['stop response 1 and send "Do this first", key-3'] },
    next: change.remembered,
  },
  'interrupt and send is refused with a code this page does not list': {
    arrange: interrupted(() => notAdmitted(refusal(422, 'invalid_control_target'))),
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.refused,
  },
  'interrupt and send met too many requests': {
    arrange: interrupted(() => notAdmitted(refusal(429, 'rate_limited', 40))),
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
      saved: 'Do this first',
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.refused,
  },

  // Stop and an interrupting message for the same response.
  'Stop was refused, then interrupt and send': {
    arrange: async (stage) => {
      await stopped(stopRefused, stopRefused)(stage);
      await stage.chooseInterrupt();
      await stage.send('Do this first');
    },
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First'],
      status: ['The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1, key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First'],
      status: ['The reply is still running.'],
      saved: 'Do this first',
    },
    next: change.stop,
  },
  'Stop is accepted, then interrupt and send': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.chooseInterrupt();
      await stage.stop();
      await stage.send('Do this first');
    },
    sees: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Sent'] },
    sent: ['send "First", key-1', 'stop response 1, key-2', 'send "Do this first", key-3'],
    received: ['First (running)', 'Do this first (queued)'],
    another: 'Send message',
    reloaded: {
      send: 'Stopping response (disabled)',
      messages: ['First'],
      queue: ['Do this first'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },
  'Stop has no answer yet, then interrupt and send': {
    arrange: async (stage) => {
      await stopped(() => noAnswerYet)(stage);
      await stage.chooseInterrupt();
      await stage.send('Do this first');
    },
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1, key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Send message',
      messages: ['First'],
      saved: 'Do this first',
      sends: ['look up key-2'],
    },
    next: 'keep',
  },
  'Stop arrived but its answer was lost, then interrupt and send': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.chooseInterrupt();
      stage.service.state.stops.push(answerLost);
      await stage.stop();
      await stage.send('Do this first');
    },
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First'],
      status: ['The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1, key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Send message',
      messages: ['First'],
      saved: 'Do this first',
      sends: ['look up key-2'],
    },
    next: change.stop,
  },
  'Stop never arrived, then interrupt and send': {
    arrange: async (stage) => {
      await whileRunning(stage);
      await stage.chooseInterrupt();
      stage.service.state.stops.push(neverArrived, neverArrived, neverArrived, neverArrived);
      await stage.stop();
      await stage.send('Do this first');
    },
    sees: {
      box: 'Do this first',
      send: 'Interrupt with message (disabled)',
      messages: ['First'],
      status: ['The reply is still running.'],
      saved: 'Do this first',
    },
    sent: ['send "First", key-1', 'stop response 1, key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      box: 'Do this first',
      send: 'Queue message (disabled)',
      messages: ['First'],
      status: ['The reply is still running.'],
      saved: 'Do this first',
      sends: ['look up key-2'],
    },
    next: change.stop,
  },
  'interrupt and send never arrived, then Stop': {
    arrange: async (stage) => {
      await interrupted(() => neverArrived)(stage);
      await stage.type('');
      await stage.stop();
      await stage.wait(60_000);
    },
    sees: {
      send: 'Stop response (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
    received: ['First (running)'],
    another: 'Interrupt with message (disabled)',
    reloaded: {
      send: 'Stop response (disabled)',
      messages: ['First', 'Do this first: Awaiting confirmation'],
      actions: ['Try again'],
      status: [interruptionLocked, 'The reply is still running.'],
    },
    presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    next: change.unlocked,
  },
  'interrupt and send is refused, then Stop': {
    arrange: async (stage) => {
      await interrupted(() => notAdmitted(refusal(422, 'invalid_interrupt_request')))(stage);
      await stage.type('');
      await stage.stop();
    },
    sees: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Not sent'] },
    sent: [
      'send "First", key-1',
      'stop response 1 and send "Do this first", key-2',
      'stop response 1, key-3',
    ],
    received: ['First (running)'],
    another: 'Send message',
    reloaded: { send: 'Stopping response (disabled)', messages: ['First'] },
    next: change.remembered,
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
    sees: {
      send: 'Stop response',
      messages: ['First', 'Also check the tests: Awaiting confirmation'],
      actions: ['Recover pending request'],
      status: [
        'We can’t confirm this response actionYour response action is awaiting confirmation.This doesn’t mean it failed. Recovery may send the same request again.',
      ],
    },
    received: ['First (running)'],
    another: 'Queue message (disabled)',
    reloaded: {
      send: 'Stop response',
      messages: ['First', 'Also check the tests: Awaiting confirmation'],
      actions: ['Recover pending request'],
      status: [
        'We can’t confirm this response actionYour response action is awaiting confirmation.This doesn’t mean it failed. Recovery may send the same request again.',
      ],
    },
    presses: { 'Recover pending request': ['steer response 1 with "Also check the tests", key-1'] },
    next: change.olderSteering,
  },

  // An answer to the Agent's last message.
  'an answer is suggested': {
    open: comparison,
    sees: {
      messages: ['Compare PostgreSQL and SQLite.'],
      actions: ['Edit suggestion 1 before sending'],
    },
    received: ['Compare PostgreSQL and SQLite. (completed)'],
    another: 'Send message',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.'],
      actions: ['Edit suggestion 1 before sending'],
    },
    presses: { 'Edit suggestion 1 before sending': [] },
    next: 'keep',
  },
  'an answer is on its way': {
    open: comparison,
    arrange: suggested(() => noAnswerYet),
    sees: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Sending…`],
      actions: ['Edit suggestion 1 before sending'],
      status: ['Sending suggestion…'],
    },
    sent: [`send "${suggestion}", key-1, as an answer`],
    received: ['Compare PostgreSQL and SQLite. (completed)', `${suggestion} (queued)`],
    another: 'Send message (disabled)',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.'],
      queue: [suggestion],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      sends: ['look up key-1'],
    },
    presses: { 'Edit suggestion 1 before sending': [] },
    next: 'keep',
  },
  'an answer is accepted': {
    open: comparison,
    arrange: suggested(),
    sees: { messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Sent`] },
    sent: [`send "${suggestion}", key-1, as an answer`],
    received: ['Compare PostgreSQL and SQLite. (completed)', `${suggestion} (queued)`],
    another: 'Send message',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.'],
      queue: [suggestion],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },
  'an answer never arrived': {
    open: comparison,
    arrange: suggested(() => neverArrived),
    sees: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Awaiting confirmation`],
      actions: [
        'Dismiss error',
        'Recover pending request',
        'Copy message',
        'Edit suggestion 1 before sending',
      ],
      status: [unreached, locked, 'Awaiting confirmation — recover the pending request.'],
    },
    sent: [`send "${suggestion}", key-1, as an answer`, 'look up key-1'],
    received: ['Compare PostgreSQL and SQLite. (completed)'],
    another: 'Send message (disabled)',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Awaiting confirmation`],
      actions: ['Recover pending request', 'Copy message', 'Edit suggestion 1 before sending'],
      status: [locked, 'Awaiting confirmation — recover the pending request.'],
      sends: ['look up key-1'],
    },
    presses: {
      'Recover pending request': ['look up key-1'],
      'Edit suggestion 1 before sending': [],
    },
    next: change.unlocked,
  },
  'an answer is refused': {
    open: comparison,
    arrange: suggested(() => notAdmitted(refusal(422, 'invalid_response_input'))),
    sees: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Not sent`],
      actions: ['Dismiss error', 'Edit suggestion 1 before sending'],
      status: ['Refused by the fixture', 'Suggestion not sent. Try again.'],
    },
    sent: [`send "${suggestion}", key-1, as an answer`],
    received: ['Compare PostgreSQL and SQLite. (completed)'],
    another: 'Send message',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.'],
      actions: ['Edit suggestion 1 before sending'],
    },
    presses: { 'Edit suggestion 1 before sending': [] },
    next: change.remembered,
  },
  'an answer comes after the conversation moved on': {
    open: comparison,
    arrange: suggested(() => notAdmitted(refusal(409, 'agent_command_not_admissible'))),
    sees: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Not sent`],
      actions: ['Dismiss error'],
      status: ['Refused by the fixture'],
    },
    sent: [`send "${suggestion}", key-1, as an answer`],
    received: ['Compare PostgreSQL and SQLite. (completed)'],
    another: 'Send message',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.'],
      actions: ['Edit suggestion 1 before sending'],
    },
    next: change.remembered,
  },
  'an answer never arrived and a draft is written': {
    open: comparison,
    arrange: async (stage) => {
      await stage.type('My own words');
      await suggested(() => neverArrived)(stage);
    },
    sees: {
      box: 'My own words',
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Awaiting confirmation`],
      actions: [
        'Dismiss error',
        'Recover pending request',
        'Copy message',
        'Edit suggestion 1 before sending',
      ],
      status: [unreached, locked, 'Awaiting confirmation — recover the pending request.'],
      saved: 'My own words',
    },
    sent: [`send "${suggestion}", key-1, as an answer`, 'look up key-1'],
    received: ['Compare PostgreSQL and SQLite. (completed)'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'My own words',
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Awaiting confirmation`],
      actions: ['Recover pending request', 'Copy message', 'Edit suggestion 1 before sending'],
      status: [locked, 'Awaiting confirmation — recover the pending request.'],
      saved: 'My own words',
      sends: ['look up key-1'],
    },
    presses: {
      'Recover pending request': ['look up key-1'],
      'Edit suggestion 1 before sending': [],
    },
    next: change.unlocked,
  },

  // Other tabs.
  'a message from another tab waits': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.admitElsewhere('From another tab');
      await stage.wait(30_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['From another tab'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    sent: ['send "First", key-1'],
    received: ['First (running)', 'From another tab (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['From another tab'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-2'] },
    next: 'keep',
  },
  'a message from another tab starts while one is on its way': {
    arrange: async (stage) => {
      stage.service.admitElsewhere('From another tab');
      await answered(() => noAnswerYet)(stage);
      await stage.start(0);
    },
    sees: {
      send: 'Stop response',
      messages: ['From another tab', 'Hello: Sending…'],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1'],
    received: ['From another tab (running)', 'Hello (queued)'],
    another: 'Queue message (disabled)',
    reloaded: {
      send: 'Stop response',
      messages: ['From another tab'],
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      sends: ['look up key-1'],
    },
    next: 'keep',
  },

  'two tabs send the same text and the first message starts': {
    arrange: async (stage) => {
      await stage.send('Hello');
      stage.service.admitElsewhere('Hello');
      await stage.start(0);
    },
    sees: {
      send: 'Stop response',
      messages: ['Hello'],
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    sent: ['send "Hello", key-1'],
    received: ['Hello (running)', 'Hello (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['Hello'],
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-2'] },
    next: 'keep',
  },
  'two tabs send the same text and the one of this tab never arrived': {
    arrange: async (stage) => {
      stage.service.admitElsewhere('Hello');
      await answered(() => neverArrived)(stage);
      await stage.start(0);
    },
    sees: {
      box: 'Hello',
      send: 'Queue message (disabled)',
      messages: ['Hello', 'Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [unreached, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    received: ['Hello (running)'],
    another: 'Queue message (disabled)',
    reloaded: {
      box: 'Hello',
      send: 'Queue message (disabled)',
      messages: ['Hello', 'Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },

  // Another Agent.
  'back from another Agent, a message was on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
    sees: { queue: ['Hello'], actions: ['Edit queued message content', 'Remove queued message 1'] },
    sent: ['send "Hello", key-1', 'look up key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 1, key-2'] },
    next: 'keep',
  },
  'back from another Agent, a message never arrived': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },
  'back from another Agent, a message was refused': {
    arrange: async (stage) => {
      await refused(422, 'invalid_response_input')(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
    sees: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: change.remembered,
  },
  'on another Agent while a message is on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.open('agt_2');
    },
    sees: {},
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {},
    next: 'keep',
  },

  // The Sandbox.
  'the Sandbox is paused': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: (stage) => stage.type('Hello'),
    sees: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-1'] },
    next: 'keep',
  },
  'the Sandbox is paused and a message is accepted': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: (stage) => stage.send('Hello'),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: 'keep',
  },
  'the Sandbox is paused and a message never arrived': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: answered(() => neverArrived),
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [unreached, locked],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Recover pending request', 'Copy message'],
      status: [locked],
      saved: 'Hello',
      sends: ['look up key-1'],
    },
    presses: { 'Recover pending request': ['look up key-1'] },
    next: change.unlocked,
  },
  'the Sandbox is being prepared': {
    open: sandbox(() => sandboxFixture('provisioning')),
    arrange: (stage) => stage.type('Hello'),
    sees: {
      box: 'Hello',
      status: ['Starting. Messages cannot be sent while the Sandbox is changing state.'],
      saved: 'Hello',
    },
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Hello',
      status: ['Starting. Messages cannot be sent while the Sandbox is changing state.'],
      saved: 'Hello',
    },
    next: 'keep',
  },

  // Access.
  'access is being checked, a draft is written': {
    arrange: async (stage) => {
      await stage.type('Hello');
      await stage.setAccess('checking');
    },
    sees: {
      box: 'Hello',
      status: [
        'Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.',
      ],
      saved: 'Hello',
    },
    another: 'Send message (disabled)',
    reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    next: 'keep',
  },
  'access is being rechecked, a draft is written': {
    arrange: async (stage) => {
      await stage.type('Hello');
      await stage.setAccess('rechecking');
    },
    sees: { box: 'Hello', editable: false, saved: 'Hello' },
    another: '-',
    reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    next: 'keep',
  },
  'access is being rechecked while a message is on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.setAccess('rechecking');
    },
    sees: { box: 'Hello', editable: false, saved: 'Hello' },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: '-',
    reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    next: 'keep',
  },
  'access is confirmed again, a message was on its way': {
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.setAccess('rechecking');
      await stage.setAccess('granted');
    },
    sees: { queue: ['Hello'], actions: ['Edit queued message content', 'Remove queued message 1'] },
    sent: ['send "Hello", key-1', 'look up key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 1, key-2'] },
    next: 'keep',
  },
  'access is confirmed again, a message was refused': {
    arrange: async (stage) => {
      await refused(422, 'invalid_response_input')(stage);
      await stage.setAccess('rechecking');
      await stage.setAccess('granted');
    },
    sees: {
      box: 'Hello',
      send: 'Send message',
      actions: ['Dismiss error'],
      status: ['Refused by the fixture'],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: change.remembered,
  },
  'access is withdrawn while a message is unconfirmed': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      await stage.setAccess('withdrawn');
    },
    sees: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: '-',
    reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    next: 'keep',
  },
  'somebody else reads the conversation': {
    open: {
      before: (service) => {
        service.state.owner = 'someone-else';
        service.start(service.admitElsewhere('First'));
      },
    },
    sees: {
      send: 'Stop response (disabled)',
      messages: ['First'],
      status: [
        'Activity status is unconfirmed',
        'Only the owner can send messages to this agent.',
        'Only the owner can stop this response.',
      ],
    },
    received: ['First (running)'],
    another: 'Queue message (disabled)',
    reloaded: {
      send: 'Stop response (disabled)',
      messages: ['First'],
      status: [
        'Activity status is unconfirmed',
        'Only the owner can send messages to this agent.',
        'Only the owner can stop this response.',
      ],
    },
    next: 'keep',
  },

  // The older protocol, which open tabs keep.
  'older protocol: a message is accepted': {
    open: older,
    arrange: (stage) => stage.send('Hello'),
    sees: { send: 'Stop response', messages: ['Hello: Sent'] },
    sent: ['send (older protocol) "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Stop response',
    reloaded: {},
    next: change.olderProtocol,
  },
  'older protocol: a message is on its way': {
    open: older,
    arrange: answered(() => noAnswerYet),
    sees: { messages: ['Hello: Sending…'], saved: 'Hello' },
    sent: ['send (older protocol) "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message (disabled)',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    next: change.olderProtocol,
  },
  'older protocol: a message arrived but its answer was lost': {
    open: older,
    arrange: answered(() => answerLost),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: [unreached],
      saved: 'Hello',
    },
    sent: ['send (older protocol) "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send (older protocol) "Hello", key-2'] },
    next: change.olderProtocol,
  },
  'older protocol: refused, not admissible': {
    open: older,
    arrange: refused(409, 'agent_not_ready'),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['Refused by the fixture'],
      saved: 'Hello',
    },
    sent: ['send (older protocol) "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send (older protocol) "Hello", key-2'] },
    next: change.olderProtocol,
  },
  'older protocol: too many requests': {
    open: older,
    arrange: refused(429, 'rate_limited', 40),
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['Too many requests in a short time. Wait a moment, then try again.'],
      saved: 'Hello',
    },
    sent: ['send (older protocol) "Hello", key-1'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send (older protocol) "Hello", key-2'] },
    next: change.olderProtocol,
  },
  'older protocol: offline before a message is sent': {
    open: older,
    arrange: async (stage) => {
      await stage.setOffline(true);
      await stage.send('Hello');
    },
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['The request was interrupted. Check the current status and try again.'],
      saved: 'Hello',
    },
    another: 'Send message',
    reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    presses: { 'Send message': [] },
    next: change.olderProtocol,
  },
  'older protocol: back from another Agent, a message was on its way': {
    open: older,
    arrange: async (stage) => {
      await answered(() => noAnswerYet)(stage);
      await stage.open('agt_2');
      await stage.open('agt_1');
    },
    sees: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    sent: ['send (older protocol) "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: { box: 'Hello', send: 'Send message', saved: 'Hello' },
    presses: { 'Send message': ['send (older protocol) "Hello", key-2'] },
    next: change.olderProtocol,
  },
  'older protocol: an answer never arrived': {
    open: { ...older, ...comparison },
    arrange: suggested(() => neverArrived),
    sees: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Awaiting confirmation`],
      actions: [
        'Dismiss error',
        'Recover pending request',
        'Copy message',
        'Edit suggestion 1 before sending',
      ],
      status: [unreached, locked, 'Awaiting confirmation — recover the pending request.'],
    },
    sent: [`send (older protocol) "${suggestion}", key-1`, 'look up key-1'],
    received: ['Compare PostgreSQL and SQLite. (completed)'],
    another: 'Send message (disabled)',
    reloaded: {
      messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Awaiting confirmation`],
      actions: ['Recover pending request', 'Copy message', 'Edit suggestion 1 before sending'],
      status: [locked, 'Awaiting confirmation — recover the pending request.'],
      sends: ['look up key-1'],
    },
    presses: {
      'Recover pending request': ['look up key-1'],
      'Edit suggestion 1 before sending': [],
    },
    next: change.olderProtocol,
  },

  // The page of an Agent that somebody shared.
  'shared Agent: a message is accepted': {
    open: shared,
    arrange: (stage) => stage.send('Hello'),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: { messages: ['Hello: Sent'] },
    next: 'keep',
  },
  'shared Agent: a message is on its way': {
    open: shared,
    arrange: answered(() => noAnswerYet),
    sees: { messages: ['Hello: Sending…'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message (disabled)',
    reloaded: { messages: ['Hello: Sent'], sends: ['look up key-1'] },
    next: 'keep',
  },
  'shared Agent: a message arrived but its answer was lost': {
    open: shared,
    arrange: answered(() => answerLost),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1', 'look up key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: { messages: ['Hello: Sent'] },
    next: 'keep',
  },
  'shared Agent: a message arrived, its answer was lost, and the text is corrected': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      await stage.send('Hello!');
    },
    sees: { messages: ['Hello: Sent', 'Hello!: Sent'] },
    sent: ['send "Hello", key-1', 'look up key-1', 'send "Hello!", key-2'],
    received: ['Hello (queued)', 'Hello! (queued)'],
    another: 'Send message',
    reloaded: { messages: ['Hello: Sent', 'Hello!: Sent'] },
    next: 'keep',
  },
  'shared Agent: a message arrived, its answer was lost, and it is written again after a reload': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      await stage.reload();
      await stage.send('Hello');
    },
    sees: { messages: ['Hello: Sent', 'Hello: Sent'] },
    sent: ['send "Hello", key-1', 'look up key-1', 'send "Hello", key-2'],
    received: ['Hello (queued)', 'Hello (queued)'],
    another: 'Send message',
    reloaded: { messages: ['Hello: Sent', 'Hello: Sent'] },
    next: 'keep',
  },
  'shared Agent: a message ran, its answer was lost, and the same text is meant once more': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      await stage.start(0);
      await stage.finish(0);
      await stage.send('Hello');
    },
    sees: { messages: ['Hello', 'Hello: Sent'] },
    sent: ['send "Hello", key-1', 'look up key-1', 'send "Hello", key-2'],
    received: ['Hello (completed)', 'Hello (queued)'],
    another: 'Send message',
    reloaded: { messages: ['Hello', 'Hello: Sent'] },
    next: 'keep',
  },
  'shared Agent: a message never arrived': {
    open: shared,
    arrange: answered(() => neverArrived),
    sees: {
      messages: [
        'Hello: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
      ],
      actions: ['Try again', 'Copy message', 'Dismiss'],
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message',
    reloaded: {
      messages: [
        'Hello: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
      ],
      actions: ['Try again', 'Copy message', 'Dismiss'],
      sends: ['look up key-1'],
    },
    presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    next: 'keep',
  },
  'shared Agent: refused, invalid text': {
    open: shared,
    arrange: refused(422, 'invalid_response_input'),
    sees: { box: 'Hello', send: 'Send message', messages: [`Not sent: ${tooLong}`] },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: {
      messages: [`Hello: Not sent: ${tooLong}`],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
    },
    presses: { 'Send message': ['send "Hello", key-2'] },
    next: 'keep',
  },
  'shared Agent: too many requests, with a time': {
    open: shared,
    arrange: refused(429, 'rate_limited', 40),
    sees: {
      box: 'Hello',
      messages: [
        'Not sent: Too many requests in a short time. Try again after 16 Sept 2026, 00:00:40 UTC.',
      ],
      status: ['Try again after 16 Sept 2026, 00:00:40 UTC.'],
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      messages: [
        'Hello: Not sent: Too many requests in a short time. Try again after 16 Sept 2026, 00:00:40 UTC.',
      ],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      status: ['Try again after 16 Sept 2026, 00:00:40 UTC.'],
    },
    next: 'keep',
  },
  'shared Agent: the server has paused new work': {
    open: shared,
    arrange: refused(503, 'admission_paused', 60),
    sees: {
      box: 'Hello',
      messages: [
        'Not sent: CMA has paused new work. Work that is already running continues. Try again after 16 Sept 2026, 00:01:00 UTC.',
      ],
      status: ['Try again after 16 Sept 2026, 00:01:00 UTC.'],
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      messages: [
        'Hello: Not sent: CMA has paused new work. Work that is already running continues. Try again after 16 Sept 2026, 00:01:00 UTC.',
      ],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      status: ['Try again after 16 Sept 2026, 00:01:00 UTC.'],
    },
    next: 'keep',
  },
  'shared Agent: refused while other text is written': {
    open: shared,
    arrange: async (stage) => {
      const late = new Promise<Response>((resolve) =>
        setTimeout(() => resolve(refusal(422, 'invalid_response_input')), 3000),
      );
      await answered(() => notAdmitted(late))(stage);
      await stage.type('Another thought');
      await stage.settle(3000);
    },
    sees: {
      box: 'Another thought',
      send: 'Send message',
      messages: [`Hello: Not sent: ${tooLong}: To restore it, empty the message box first.`],
      actions: ['Restore to draft (disabled)', 'Copy message', 'Dismiss'],
    },
    sent: ['send "Hello", key-1'],
    another: 'Send message',
    reloaded: {
      messages: [`Hello: Not sent: ${tooLong}`],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
    },
    presses: { 'Send message': ['send "Another thought", key-2'] },
    next: 'keep',
  },
  'shared Agent: offline before a message is sent': {
    open: shared,
    arrange: async (stage) => {
      await stage.setOffline(true);
      await stage.send('Hello');
    },
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Not sent: CMA could not be reached. Check your connection, then try again.'],
    },
    another: 'Send message',
    reloaded: { box: 'absent', editable: false, send: 'absent' },
    presses: { 'Send message': [] },
    next: 'keep',
  },
  'shared Agent: writing is withdrawn after a lost answer': {
    open: shared,
    arrange: async (stage) => {
      await answered(() => answerLost)(stage);
      stage.service.state.mayWrite = false;
      await stage.press('Refresh access');
    },
    sees: { box: 'absent', editable: false, send: 'absent', messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1', 'look up key-1'],
    received: ['Hello (queued)'],
    another: '-',
    reloaded: { box: 'absent', editable: false, send: 'absent', messages: ['Hello: Sent'] },
    next: 'keep',
  },
  'shared Agent: a message waits behind the response': {
    open: shared,
    arrange: withQueued,
    sees: { send: 'Stop response', messages: ['First', 'Second: Sent'] },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (running)', 'Second (queued)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First', 'Second: Sent'] },
    next: 'keep',
  },
  'shared Agent: a short text that was sent before waits again': {
    open: shared,
    arrange: async (stage) => {
      await stage.send('Yes');
      await stage.start(0);
      await stage.finish(0);
      await stage.send('Go on');
      await stage.start(1);
      await stage.send('Yes');
    },
    sees: { send: 'Stop response', messages: ['Yes', 'Go on', 'Yes: Sent'] },
    sent: ['send "Yes", key-1', 'send "Go on", key-2', 'send "Yes", key-3'],
    received: ['Yes (completed)', 'Go on (running)', 'Yes (queued)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['Yes', 'Go on', 'Yes: Sent'] },
    next: 'keep',
  },
  'shared Agent: a waiting message starts': {
    open: shared,
    arrange: async (stage) => {
      await withQueued(stage);
      await stage.finish(0);
      await stage.start(1);
    },
    sees: { send: 'Stop response', messages: ['First', 'Second'] },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (completed)', 'Second (running)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First', 'Second'] },
    next: 'keep',
  },
  'shared Agent: a waiting message expires': {
    open: shared,
    arrange: async (stage) => {
      await withQueued(stage);
      stage.service.expire(stage.service.admitted[1]!);
      await stage.finish(0);
    },
    sees: {
      messages: ['First', 'Second: Expired before starting'],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
    },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (completed)', 'Second (expired)'],
    another: 'Send message',
    reloaded: {
      messages: ['First', 'Second: Expired before starting'],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
    },
    presses: { 'Restore to draft': [] },
    next: 'keep',
  },
  'shared Agent on the older protocol: a message is accepted': {
    open: { shared: true, protocol: 'v1' },
    arrange: (stage) => stage.send('Hello'),
    sees: {},
    sent: ['send (shared page) "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {},
    next: 'keep',
  },
  'shared Agent on the older protocol: a message arrived but its answer was lost': {
    open: { shared: true, protocol: 'v1' },
    arrange: answered(() => answerLost),
    sees: {
      messages: [
        'Hello: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
      ],
      actions: ['Try again', 'Copy message', 'Dismiss'],
    },
    sent: ['send (shared page) "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      messages: [
        'Hello: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
      ],
      actions: ['Try again', 'Copy message', 'Dismiss'],
    },
    presses: { 'Try again': ['send (shared page) "Hello", key-1'] },
    next: 'keep',
  },
  'shared Agent on the older protocol: a message never arrived': {
    open: { shared: true, protocol: 'v1' },
    arrange: answered(() => neverArrived),
    sees: {
      messages: [
        'Hello: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
      ],
      actions: ['Try again', 'Copy message', 'Dismiss'],
    },
    sent: ['send (shared page) "Hello", key-1'],
    another: 'Send message',
    reloaded: {
      messages: [
        'Hello: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
      ],
      actions: ['Try again', 'Copy message', 'Dismiss'],
    },
    presses: { 'Try again': ['send (shared page) "Hello", key-1'] },
    next: 'keep',
  },
  'shared Agent on the older protocol: refused, invalid text': {
    open: { shared: true, protocol: 'v1' },
    arrange: refused(422, 'invalid_agent_request'),
    sees: { box: 'Hello', send: 'Send message', messages: ['Not sent'] },
    sent: ['send (shared page) "Hello", key-1'],
    another: 'Send message',
    reloaded: {
      messages: ['Hello: Not sent'],
      actions: ['Restore to draft', 'Copy message', 'Dismiss'],
    },
    presses: { 'Send message': ['send (shared page) "Hello", key-2'] },
    next: 'keep',
  },

  'the Sandbox starts for a waiting message': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: startingWith(starting),
    sees: { messages: ['Hello: Sent'], status: ['Resuming — this can take a few minutes'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      status: ['Resuming — this can take a few minutes'],
    },
    next: change.runsNext,
  },
  'the Sandbox did not start for a waiting message': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: startingWith(starting, startFailed),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: change.runsNext,
  },
  'the Sandbox starts again after a failed start': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: startingWith(starting, startFailed, starting),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      status: ['Resuming — this can take a few minutes'],
    },
    next: change.runsNext,
  },
  'the Sandbox runs after a failed start': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: startingWith(starting, startFailed, starting, () => sandboxFixture()),
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: change.runsNext,
  },
  'the first message of a new Agent waits until the Sandbox runs': {
    open: newAgent,
    arrange: async (stage) => {
      await stage.send('Hello');
      stage.service.state.sandbox = { ...sandboxFixture(), revision: 6 };
      stage.service.state.detail = AGENT_DETAIL;
      await stage.wait(4000);
    },
    sees: { messages: ['Hello: Sent'] },
    sent: ['send "Hello", key-1'],
    received: ['Hello (queued)'],
    another: 'Send message',
    reloaded: {
      queue: ['Hello'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    next: change.runsNext,
  },
  'the connections are checked before a message is sent': {
    open: sandbox(() => sandboxFixture('paused')),
    arrange: async (stage) => {
      vi.mocked(connectionClient.check).mockReturnValue(new Promise(() => {}));
      await stage.send('Hello');
    },
    sees: { messages: ['Hello: Sending…'], saved: 'Hello' },
    another: 'Send message (disabled)',
    reloaded: { box: 'Hello', saved: 'Hello' },
    next: change.checkedFirst,
  },
  'the account cannot be read three times when a message is sent': {
    arrange: async (stage) => {
      const { accountChecks } = stage.service.state;
      for (let left = 3; left > 0; left -= 1)
        accountChecks.push(() => Promise.reject(new ApiError(503, 'Unavailable')));
      await stage.send('Hello');
      await stage.wait(10_000);
    },
    sees: {
      box: 'Hello',
      send: 'Send message',
      messages: ['Hello: Not sent'],
      actions: ['Dismiss error'],
      status: ['CMA had a problem on its side. Try again in a moment.'],
      saved: 'Hello',
    },
    another: 'Send message',
    reloaded: {
      box: 'absent',
      editable: false,
      send: 'absent',
      actions: ['Try again (disabled)'],
      status: ['Opening Agent'],
      saved: 'Hello',
    },
    presses: { 'Send message': [] },
    next: change.accountUnread,
  },
  'somebody else has signed in before a lost message is looked up': {
    arrange: async (stage) => {
      await answered(() => neverArrived)(stage);
      stage.service.state.viewer = 'another-person';
    },
    sees: {
      box: 'Hello',
      messages: ['Hello: Awaiting confirmation'],
      actions: ['Dismiss error', 'Recover pending request', 'Copy message'],
      status: [
        'CMA could not be reached. Check your connection, then try again.',
        'We can’t confirm this message arrivedYour message is awaiting confirmation. Recover it before sending another message.This doesn’t mean it failed. Recovery may send the same request again.',
      ],
      saved: 'Hello',
    },
    sent: ['send "Hello", key-1', 'look up key-1'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'absent',
      editable: false,
      send: 'absent',
      actions: ['Try again'],
      status: ['Agent unavailableYour sign-in changed. Open the Agent again to continue.'],
      saved: 'Hello',
    },
    presses: { 'Recover pending request': [] },
    next: change.unlocked,
  },
  'Stop is pressed while a message is on its way': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.answers.push(noAnswerYet);
      await stage.send('Second');
      await stage.type('');
      await stage.stop();
    },
    sees: {
      send: 'Stopping response (disabled)',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'stop response 1, key-3',
      'look up key-2',
    ],
    received: ['First (running)', 'Second (queued)'],
    another: 'Send message',
    reloaded: {
      send: 'Stopping response (disabled)',
      messages: ['First'],
      queue: ['Second'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    next: change.stopApart,
  },
  'another tab removes a waiting message': {
    arrange: async (stage) => {
      await withQueued(stage);
      stage.service.removeElsewhere(stage.service.admitted[1]!);
      await stage.wait(15_000);
    },
    sees: { send: 'Stop response', messages: ['First'] },
    sent: ['send "First", key-1', 'send "Second", key-2'],
    received: ['First (running)', 'Second (cancelled)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First'] },
    next: change.removedElsewhere,
  },
  'another tab removes a message while its answer is on its way': {
    arrange: async (stage) => {
      await whileRunning(stage);
      let answer: (response: Response) => void = () => {};
      stage.service.answers.push(admittedAnd(new Promise((resolve) => (answer = resolve))));
      await stage.send('Second');
      await stage.wait(15_000);
      stage.service.removeElsewhere(stage.service.admitted[1]!);
      await stage.wait(15_000);
      answer(stage.service.receiptOf(stage.service.admitted[1]!));
      await stage.wait(15_000);
    },
    sees: { send: 'Stop response', messages: ['First'] },
    sent: ['send "First", key-1', 'send "Second", key-2', 'look up key-2'],
    received: ['First (running)', 'Second (cancelled)'],
    another: 'Queue message',
    reloaded: { send: 'Stop response', messages: ['First'] },
    next: change.removedElsewhere,
  },
  'a removal met a change in another tab': {
    arrange: async (stage) => {
      await withQueued(stage);
      stage.service.editElsewhere(stage.service.admitted[1]!, 'Second, from another tab');
      await stage.press('Remove queued message 1');
      await stage.wait(15_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, from another tab'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
      status: ["We couldn't confirm that this message was removed. It may still be sent."],
    },
    sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
    received: ['First (running)', 'Second, from another tab (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, from another tab'],
      actions: ['Edit queued message content', 'Remove queued message 1'],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    next: change.notApplied,
  },
  'an edit met a change in another tab': {
    arrange: async (stage) => {
      await withQueued(stage);
      stage.service.editElsewhere(stage.service.admitted[1]!, 'Second, from another tab');
      await stage.editQueued(1, 'Second, edited');
      await stage.wait(15_000);
    },
    sees: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, from another tab'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1',
        'Copy edit',
        'Dismiss draft',
      ],
    },
    sent: [
      'send "First", key-1',
      'send "Second", key-2',
      'change message 2 to "Second, edited", key-3',
    ],
    received: ['First (running)', 'Second, from another tab (queued)'],
    another: 'Queue message',
    reloaded: {
      send: 'Stop response',
      messages: ['First'],
      queue: ['Second, from another tab'],
      actions: [
        'Edit queued message content',
        'Remove queued message 1',
        'Copy edit',
        'Dismiss draft',
      ],
    },
    presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    next: 'keep',
  },
  // The interruption is not taken for the message of the other tab, so the page still asks about it.
  'another tab waits with the same text, and interrupt and send never arrives': {
    arrange: async (stage) => {
      await whileRunning(stage);
      stage.service.admitElsewhere('Continue');
      await stage.wait(11_000);
      await stage.chooseInterrupt();
      stage.service.state.interruptions.push(neverArrived);
      await stage.send('Continue');
      await stage.finish(0);
      await stage.start(1);
      await stage.finish(1);
    },
    sees: {
      box: 'Continue',
      messages: ['First', 'Continue', 'Continue: Awaiting confirmation'],
      actions: ['Try again'],
      status: ['We couldn’t confirm your new message. Your draft is saved.Try again'],
      saved: 'Continue',
    },
    sent: ['send "First", key-1', 'stop response 1 and send "Continue", key-2'],
    received: ['First (completed)', 'Continue (completed)'],
    another: 'Send message (disabled)',
    reloaded: {
      box: 'Continue',
      messages: ['First', 'Continue', 'Continue: Awaiting confirmation'],
      actions: ['Try again'],
      status: ['We couldn’t confirm your new message. Your draft is saved.Try again'],
      saved: 'Continue',
    },
    presses: { 'Try again': ['stop response 1 and send "Continue", key-2'] },
    next: change.unlocked,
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
    opened = await openStage(open);
    await arrange?.(opened);
    return opened;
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
