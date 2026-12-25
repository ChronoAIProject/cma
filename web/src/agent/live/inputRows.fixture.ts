import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { connectionClient } from '../../connections/client';
import { tabStorage } from '../../state/persisted';
import { AGENT_DETAIL } from '../../test/agent';
import { BOOTSTRAP_AGENT, bootstrapSandbox } from '../../test/bootstrap';
import { sandboxFixture } from '../../test/hierarchy';
import { attachmentMessage, type DraftAttachment } from '../attachments';
import { MESSAGE_REFUSED } from '../controllerError';
import { saveAgentDraft } from '../draftStorage';
import { agentTransportJournal } from '../transport/journal';
import { refusal, VIEWER, type Answer, type InputService } from './inputService.fixture';
import {
  openStage,
  type InputScreen,
  type Stage,
  type StageOptions,
} from './inputSituations.fixture';

interface Situation {
  readonly open?: StageOptions;
  readonly arrange?: (stage: Stage) => Promise<unknown>;
  /** `arrange` ends with a reload that lets requests under way fail. */
  readonly cutsOff?: true;
  /** What the page shows. Anything left out is as on an idle page. */
  readonly sees: Partial<InputScreen>;
  /** Everything the page sent about messages until then. */
  readonly sent?: readonly string[];
  /** What the Agent has got. A message that is here twice was sent twice. */
  readonly received?: readonly string[];
  /** The send button once other text is written. */
  readonly another: string;
  /** What a page load at this moment shows and sends. Left out if it changes and sends nothing. */
  readonly reloaded?: Partial<InputScreen> & { readonly sends?: readonly string[] };
  /** Each enabled button that acts on a message, and what a press sends. Equal ones are counted. */
  readonly presses?: Readonly<Record<string, readonly string[]>>;
}

export const idle: InputScreen = {
  box: '',
  editable: true,
  send: 'Send message (disabled)',
  messages: [],
  queue: [],
  actions: [],
  status: [],
  saved: '',
  notes: [],
};
const notAdmitted = (heard: Answer['heard']) => ({ admitted: false, heard }) as Answer;
const admittedAnd = (heard: Answer['heard']) => ({ admitted: true, heard }) as Answer;
const noAnswerYet = admittedAnd('nothing');
export const answerLost = admittedAnd('connection lost');
const neverArrived = notAdmitted('connection lost');

/** One message meets one answer. */
const answered = (answer: () => Answer) => async (stage: Stage) => {
  stage.service.answers.push(answer());
  await stage.send('Hello');
};
const refused = (status: number, code: string, retryAfter?: number) =>
  answered(() => notAdmitted(refusal(status, code, retryAfter)));

/** The conversation says that the Agent has stopped, and only then the refusal arrives. */
async function stoppedMeanwhile(stage: Stage) {
  let answer!: (response: Response) => void;
  stage.service.answers.push(notAdmitted(new Promise<Response>((resolve) => (answer = resolve))));
  await stage.send('Hello');
  stage.service.history('agt_1').add({ type: 'stopped', reason: 'Owner requested stop' });
  await stage.settle();
  answer(refusal(409, 'agent_command_not_admissible'));
  await stage.settle();
}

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
const unavailable = () => Promise.resolve(refusal(503, 'unavailable'));
/** From now on the list of what waits cannot be read, for long enough that the page knows it. */
async function unlisted(stage: Stage) {
  stage.service.state.list = unavailable;
  await stage.wait(60_000);
}
/** The first reply ends, and the second message starts. */
async function started(stage: Stage) {
  await stage.finish(0);
  await stage.start(1);
}
async function expired(stage: Stage) {
  stage.service.expire(stage.service.admitted[1]!);
  await stage.wait(60_000);
}
async function parked(stage: Stage) {
  stage.service.park(stage.service.admitted[1]!);
  await stage.wait(60_000);
}
/** Another part of the running reply. Everything on the page is drawn again. */
async function saysMore(stage: Stage) {
  stage.service
    .history('agt_1')
    .add({ type: 'message', role: 'assistant', content: 'One moment.' });
  await stage.settle(1000);
}
const otherTab = {
  before: (service: InputService) => {
    service.start(service.admitElsewhere('First'));
    service.admitElsewhere('From another tab');
  },
};
/** The same for the message of another tab. It never reaches the server. */
async function editedOther(stage: Stage) {
  await stage.settle(2000);
  stage.service.state.changes.push(neverArrived);
  await stage.editQueued(1, 'From another tab, edited');
}
/** A reload cuts off the question who is signed in, which goes out before the request itself. */
const cutOff = (
  act: (stage: Stage) => Promise<unknown>,
  before?: (stage: Stage) => Promise<unknown>,
) => ({
  arrange: async (stage: Stage) => {
    await before?.(stage);
    const { accountChecks } = stage.service.state;
    accountChecks.push(() => new Promise(() => {}));
    await act(stage);
    expect(accountChecks).toEqual([]);
    await stage.reload(true);
  },
  cutsOff: true as const,
});
const id = `att_${'a'.repeat(64)}`;
const file = { name: 'budget.txt', size: 13, mediaType: 'text/plain' };
const uploaded = {
  ...file,
  id,
  agentId: 'agt_1',
  path: `/home/attachments/agt_1/${id}/budget.txt`,
};
const budget: DraftAttachment = {
  key: 'budget',
  status: 'ready',
  description: file,
  uploaded: { ...uploaded, sha256: 'a'.repeat(64) },
};
/** The message box has a file from the start. */
const withFile: StageOptions = {
  before: () =>
    saveAgentDraft(VIEWER, 'agt_1', { revision: 'one', content: '', attachments: [budget] }),
};
/** Nobody can say who is signed in for a while. How often the page asks meanwhile is its own affair. */
async function withoutAccount(stage: Stage, act: () => Promise<void>) {
  const { accountChecks } = stage.service.state;
  for (let left = 3; left > 0; left -= 1)
    accountChecks.push(() => Promise.reject(new ApiError(503, 'Unavailable')));
  await act();
  await stage.wait(10_000);
  accountChecks.length = 0;
}
const tooMany = () => notAdmitted(refusal(429, 'rate_limited', 40));
const saveNothing = () =>
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
/** From the moment on at which the server has the message, the browser saves nothing. */
const unsaved = async (stage: Stage) => {
  stage.service.answers.push({
    admitted: true,
    heard: new Promise<Response>((resolve) =>
      setTimeout(() => {
        saveNothing();
        resolve(
          new Response(new ReadableStream(), {
            headers: {
              'content-type': 'text/event-stream',
              'x-cma-response-id': 'resp_1',
              'x-cma-command-id': 'cmd_1',
            },
          }),
        );
      }, 1000),
    ),
  } as Answer);
  await stage.send('Hello');
  await stage.settle(3000);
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
const editUnconfirmed = "We couldn't confirm that this message was edited. (quiet)";
/** What stands at an edit besides its buttons. */
const openEdit = [
  'Edit awaiting confirmation',
  '[Second, edited]',
  'The edit is saved in this browser. It has not been confirmed. (quiet)',
];
const refusedEdit = [
  'Unapplied edit',
  '[Second, edited]',
  'The edit is saved in this browser. (quiet)',
];
const lateEdit = [
  'Unapplied edit',
  '[Second, edited]',
  'The queued message changed before this edit could be applied. Copy your draft to use it again.',
];
const unknownEdit = [
  'Unconfirmed edit',
  '[Second, edited]',
  'We can’t tell whether this edit was applied. Compare it with the message.',
];
const removalUnconfirmed =
  "We couldn't confirm that this message was removed. It may still be sent.";
const twoSent = ['send "First", key-1', 'send "Second", key-2'];
const unanswered = (text: string) =>
  `${text}: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.`;

/**
 * What the page shows and sends in each situation. One table, and `inputRows.<group>.ui.test.tsx`
 * runs each group. Every field is checked in every row, also one that is left out: without
 * `reloaded` the test expects that a reload changes nothing on the screen and sends nothing.
 */
export const inputRows = {
  messages: {
    'nothing is written': {
      sees: {},
      another: 'Send message',
    },
    'text is written': {
      arrange: (stage) => stage.type('Hello'),
      sees: { box: 'Hello', send: 'Send message', saved: 'Hello' },
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-1'] },
    },

    // A message to a quiet Agent.
    'a message is on its way': {
      arrange: answered(() => noAnswerYet),
      sees: { messages: ['Hello: Sending…'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message (disabled)',
      reloaded: { messages: ['Hello: Sent'], sends: ['look up key-1'] },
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
        messages: ['Hello: Sent'],
        saved: 'Another thought',
        sends: ['look up key-1'],
      },
    },
    'a message is accepted': {
      arrange: (stage) => stage.send('Hello'),
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'the Agent works on a message': {
      arrange: whileRunning,
      sees: { send: 'Stop response', messages: ['First'] },
      sent: ['send "First", key-1'],
      received: ['First (running)'],
      another: 'Queue message',
    },
    'the first message of a new Agent is accepted while its Sandbox starts': {
      open: newAgent,
      arrange: (stage) => stage.send('Hello'),
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'the first message of a new Agent has no answer yet': {
      open: newAgent,
      arrange: answered(() => noAnswerYet),
      sees: { messages: ['Hello: Sending…'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message (disabled)',
      reloaded: { messages: ['Hello: Sent'], sends: ['look up key-1'] },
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
    },

    // The answer to a message is lost.
    'a message arrived but its answer was lost': {
      arrange: answered(() => answerLost),
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1', 'look up key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'a message never arrived': {
      arrange: answered(() => neverArrived),
      sees: { messages: [unanswered('Hello')], actions: ['Try again', 'Copy message', 'Dismiss'] },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'a message never arrived and other text is written': {
      arrange: async (stage) => {
        await answered(() => neverArrived)(stage);
        await stage.type('Another thought');
      },
      sees: {
        box: 'Another thought',
        send: 'Send message',
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        saved: 'Another thought',
      },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        box: 'Another thought',
        send: 'Send message',
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        saved: 'Another thought',
        sends: ['look up key-1'],
      },
      presses: {
        'Send message': ['send "Another thought", key-2'],
        'Try again': ['look up key-1', 'send "Hello", key-1'],
      },
    },

    // The server refuses a message.
    'refused, invalid text': {
      arrange: refused(422, 'invalid_response_input'),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: [
          'Not sent: The Agent can’t take this message. It may be too long. Change it, then send it again.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'refused, not admissible': {
      arrange: refused(409, 'agent_command_not_admissible'),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: [
          'Not sent: The Agent didn’t take this message. Check its status and the conversation, then try again.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'refused, because the Agent stopped while the message was on its way': {
      arrange: stoppedMeanwhile,
      sees: {
        box: 'Hello',
        editable: false,
        messages: [
          'Not sent: This Agent has stopped and cannot be restarted. To end only the current turn, use Stop response in the message composer.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: '-',
    },
    'refused, because the Agent stopped, and it can be restarted': {
      open: {
        before: ({ state }) => (state.detail = { ...state.detail, restartAvailable: true }),
      },
      arrange: stoppedMeanwhile,
      sees: {
        box: 'Hello',
        editable: false,
        messages: ['Not sent: This Agent has stopped. Use Restart Agent to continue.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: '-',
    },
    'refused, the budget is used up': {
      arrange: refused(402, 'owner_budget_exhausted'),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: [
          'Not sent: The daily model budget for this account has been used. Try again after the daily budget resets or more budget is available.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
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
        messages: [
          'Hello: Not sent: The Agent can’t take this message. It may be too long. Change it, then send it again.: To restore it, empty the message box first.',
        ],
        actions: ['Restore to draft (disabled)', 'Copy message', 'Dismiss'],
        saved: 'Another thought',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Another thought", key-2'] },
    },
    'answered with an admission conflict': {
      arrange: refused(409, 'agent_command_admission_conflict'),
      sees: {
        messages: [
          'Hello: Awaiting confirmation: The Agent changed while your message was on its way. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: The Agent changed while your message was on its way. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'answered with a key conflict': {
      arrange: refused(422, 'agent_command_key_conflict'),
      sees: {
        messages: [
          'Hello: Not confirmed: We can’t find out whether this message arrived. The server may already have received it. Check the conversation before you send it again. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Restore to draft': [] },
    },
    'the server rolled the message back': {
      arrange: refused(503, 'agent_command_admission_aborted'),
      sees: {
        messages: [
          'Hello: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'a gateway answered instead of the server': {
      arrange: answered(() => notAdmitted(new Response('Bad gateway', { status: 502 }))),
      sees: {
        messages: [
          'Hello: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'the server is unavailable': {
      arrange: refused(503, 'response_unavailable'),
      sees: {
        messages: [
          'Hello: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'the server has paused new work': {
      arrange: refused(503, 'admission_paused', 60),
      sees: {
        box: 'Hello',
        messages: [
          'Not sent: CMA has paused new work. Work that is already running continues. Try again after 16 Sept 2026, 00:01:00 UTC.',
        ],
        status: ['Try again after 16 Sept 2026, 00:01:00 UTC.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message (disabled)',
    },
    'the server is full': {
      arrange: refused(503, 'session_capacity_unavailable', 60),
      sees: {
        box: 'Hello',
        messages: [
          'Not sent: Too many Agents are working at the same time. Try again after 16 Sept 2026, 00:01:00 UTC.',
        ],
        status: ['Try again after 16 Sept 2026, 00:01:00 UTC.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message (disabled)',
    },
    // The browser signs in with a cookie, which the server checks before it stores anything. So these
    // refusals are taken for certain (`commandAnswer` names the one exception).
    'the sign-in expired': {
      arrange: refused(401, 'session_renewal_required'),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: ['Not sent: Your sign-in has expired. Reload the page to sign in again.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'the account may not send': {
      arrange: refused(403, 'response_forbidden'),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: ['Not sent: You do not have access to this Agent.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'too many requests, with a time': {
      arrange: refused(429, 'rate_limited', 40),
      sees: {
        box: 'Hello',
        messages: [
          'Not sent: Too many requests in a short time. Try again after 16 Sept 2026, 00:00:40 UTC.',
        ],
        status: ['Try again after 16 Sept 2026, 00:00:40 UTC.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message (disabled)',
    },
    'too many requests, the time has passed': {
      arrange: async (stage) => {
        await refused(429, 'rate_limited', 40)(stage);
        await stage.wait(41_000);
      },
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: [
          'Not sent: Too many requests in a short time. Try again after 16 Sept 2026, 00:00:40 UTC.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      reloaded: {
        box: 'Hello',
        messages: [
          'Not sent: Too many requests in a short time. Try again after 16 Sept 2026, 00:00:40 UTC.',
        ],
        status: ['Try again after 16 Sept 2026, 00:00:40 UTC.'],
        saved: 'Hello',
      },
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'too many requests, without a time': {
      arrange: refused(429, 'rate_limited'),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: ['Not sent: Too many requests in a short time. Wait a moment, then try again.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'the queue is full, with a time': {
      arrange: refused(429, 'agent_command_queue_full', 40),
      sees: {
        box: 'Hello',
        messages: [
          'Not sent: The Agent request queue is full. Try again after 16 Sept 2026, 00:00:40 UTC.',
        ],
        status: ['Try again after 16 Sept 2026, 00:00:40 UTC.'],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message (disabled)',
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
        messages: [
          'Not sent: The request was interrupted. Check the current status and try again.',
        ],
        saved: 'Hello',
      },
      another: 'Send message',
      reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
      presses: { 'Send message': [] },
    },
    // A reload while the page asks who is signed in. The page before still hears that this failed.
    'a reload cuts off a message before it leaves': {
      ...cutOff((stage) => stage.send('Hello')),
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: ['Not sent: CMA could not be reached. Check your connection, then try again.'],
        saved: 'Hello',
      },
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-1'] },
    },
    'a reload cuts off a message with a file before it leaves': {
      open: withFile,
      ...cutOff((stage) => stage.send('Look at this')),
      sees: {
        box: 'Look at this',
        send: 'Send message',
        messages: ['Not sent: CMA could not be reached. Check your connection, then try again.'],
        actions: ['Remove budget.txt'],
        saved: 'Look at this',
      },
      another: 'Send message',
      presses: {
        'Send message': [`send "${attachmentMessage('Look at this', [budget])}", key-1`],
        'Remove budget.txt': [],
      },
    },
    'a reload cuts off an answer before it leaves': {
      open: comparison,
      ...cutOff(suggested()),
      sees: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          `${suggestion}: Not sent: CMA could not be reached. Check your connection, then try again.`,
        ],
        actions: [
          'Edit suggestion 1 before sending',
          'Restore to draft',
          'Copy message',
          'Dismiss',
        ],
        status: ['Suggestion not sent. Try again.'],
      },
      received: ['Compare PostgreSQL and SQLite. (completed)'],
      another: 'Send message',
      presses: { 'Edit suggestion 1 before sending': [], 'Restore to draft': [] },
    },
    'a reload cuts off interrupt and send before it leaves': {
      ...cutOff(
        (stage) => stage.send('Do this first'),
        async (stage) => {
          await whileRunning(stage);
          await stage.chooseInterrupt();
        },
      ),
      // The page opens with "Queue" chosen.
      sees: {
        box: 'Do this first',
        send: 'Queue message',
        messages: [
          'First',
          'Not sent: CMA could not be reached. Check your connection, then try again.',
        ],
        saved: 'Do this first',
      },
      sent: ['send "First", key-1'],
      received: ['First (running)'],
      another: 'Queue message',
      presses: { 'Queue message': ['send "Do this first", key-2'] },
    },
    'a reload cuts off "Try again" before it leaves': {
      ...cutOff(
        (stage) => stage.press('Try again'),
        answered(() => neverArrived),
      ),
      sees: { messages: [unanswered('Hello')], actions: ['Try again', 'Copy message', 'Dismiss'] },
      sent: ['send "Hello", key-1', 'look up key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'offline while a message is on its way, then online': {
      arrange: async (stage) => {
        await answered(() => neverArrived)(stage);
        await stage.setOffline(true);
        await stage.wait(5000);
        await stage.setOffline(false);
        await stage.settle(5000);
      },
      sees: { messages: [unanswered('Hello')], actions: ['Try again', 'Copy message', 'Dismiss'] },
      sent: ['send "Hello", key-1', 'look up key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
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
    },
    'interrupt and send is accepted': {
      arrange: interrupted(() => admittedAnd('receipt')),
      sees: { send: 'Stopping response (disabled)', messages: ['First', 'Do this first: Sent'] },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)', 'Do this first (queued)'],
      another: 'Interrupt with message',
    },
    'interrupt and send has no answer yet': {
      arrange: interrupted(() => noAnswerYet),
      sees: {
        send: 'Stopping response (disabled)',
        messages: ['First', 'Do this first: Sending…'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)', 'Do this first (queued)'],
      another: 'Interrupt with message (disabled)',
      reloaded: {
        send: 'Stop response',
        messages: [
          'First',
          'Do this first: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
    },
    'interrupt and send arrived but its answer was lost': {
      arrange: interrupted(() => answerLost),
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Do this first: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)', 'Do this first (queued)'],
      another: 'Interrupt with message',
      presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    },
    'interrupt and send never arrived': {
      arrange: interrupted(() => neverArrived),
      sees: {
        send: 'Stop response',
        messages: ['First', unanswered('Do this first')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)'],
      another: 'Interrupt with message',
      presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    },
    'interrupt and send never arrived and other text is written': {
      arrange: async (stage) => {
        await interrupted(() => neverArrived)(stage);
        await stage.type('Another thought');
      },
      sees: {
        box: 'Another thought',
        send: 'Interrupt with message',
        messages: ['First', unanswered('Do this first')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        saved: 'Another thought',
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)'],
      another: 'Interrupt with message',
      reloaded: {
        box: 'Another thought',
        send: 'Queue message',
        messages: ['First', unanswered('Do this first')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        saved: 'Another thought',
      },
      presses: {
        'Interrupt with message': ['stop response 1 and send "Another thought", key-3'],
        'Try again': ['stop response 1 and send "Do this first", key-2'],
      },
    },
    'interrupt and send never arrived and the response ended': {
      arrange: async (stage) => {
        await interrupted(() => neverArrived)(stage);
        await stage.finish(0);
      },
      sees: {
        messages: ['First', unanswered('Do this first')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (completed)'],
      another: 'Send message',
      presses: {
        'Try again': [
          'stop response 1 and send "Do this first", key-2',
          'send "Do this first", key-3, after turn 1',
        ],
      },
    },
    'interrupt and send lost its answer, but the message runs': {
      arrange: async (stage) => {
        await interrupted(() => answerLost)(stage);
        await stage.finish(0, 'turn_cancelled');
        await stage.start(1);
      },
      sees: { send: 'Stop response', messages: ['First', 'Do this first'] },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (completed)', 'Do this first (running)'],
      another: 'Interrupt with message',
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
    },
    'interrupt and send is refused': {
      arrange: interrupted(() => notAdmitted(refusal(422, 'invalid_interrupt_request'))),
      sees: {
        send: 'Stop response',
        messages: ['First', 'Do this first: Not sent: Your message wasn’t sent. Please try again.'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)'],
      another: 'Interrupt with message',
      presses: { 'Restore to draft': [] },
    },
    'interrupt and send is refused with a code this page does not list': {
      arrange: interrupted(() => notAdmitted(refusal(422, 'invalid_control_target'))),
      sees: {
        send: 'Stop response',
        messages: ['First', `Do this first: Not sent: ${MESSAGE_REFUSED}`],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)'],
      another: 'Interrupt with message',
      presses: { 'Restore to draft': [] },
    },
    'interrupt and send met too many requests': {
      arrange: interrupted(() => notAdmitted(refusal(429, 'rate_limited', 40))),
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Do this first: Not sent: Too many requests in a short time. Try again after 16 Sept 2026, 00:00:40 UTC.',
        ],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
        status: ['Try again after 16 Sept 2026, 00:00:40 UTC.'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Do this first", key-2'],
      received: ['First (running)'],
      another: 'Interrupt with message (disabled)',
      presses: { 'Restore to draft': [] },
    },

    // Stop and an interrupting message for the same response.
    'Stop was refused, then interrupt and send': {
      arrange: async (stage) => {
        await stopped(stopRefused, stopRefused)(stage);
        await stage.chooseInterrupt();
        await stage.send('Do this first');
      },
      sees: {
        send: 'Stop response (disabled)',
        messages: ['First'],
        queue: ['Do this first'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        status: ['The reply is still running.'],
      },
      sent: [
        'send "First", key-1',
        'stop response 1, key-2',
        'stop response 1 and send "Do this first", key-3',
      ],
      received: ['First (running)', 'Do this first (queued)'],
      another: 'Interrupt with message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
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
        send: 'Stop response (disabled)',
        messages: ['First'],
        queue: ['Do this first'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        status: ['The reply is still running.'],
      },
      sent: [
        'send "First", key-1',
        'stop response 1, key-2',
        'stop response 1 and send "Do this first", key-3',
      ],
      received: ['First (running)', 'Do this first (queued)'],
      another: 'Interrupt with message',
      reloaded: {
        send: 'Stopping response (disabled)',
        messages: ['First', 'Do this first: Sent'],
        sends: ['look up key-2'],
      },
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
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
        send: 'Stop response (disabled)',
        messages: ['First'],
        queue: ['Do this first'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        status: ['The reply is still running.'],
      },
      sent: [
        'send "First", key-1',
        'stop response 1, key-2',
        'stop response 1 and send "Do this first", key-3',
      ],
      received: ['First (running)', 'Do this first (queued)'],
      another: 'Interrupt with message',
      reloaded: {
        send: 'Stop response (disabled)',
        messages: ['First'],
        queue: ['Do this first'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        status: ['The reply is still running.'],
        sends: ['look up key-2'],
      },
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'interrupt and send never arrived, then Stop': {
      arrange: async (stage) => {
        await interrupted(() => neverArrived)(stage);
        await stage.type('');
        await stage.stop();
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stopping response (disabled)',
        messages: ['First', unanswered('Do this first')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        status: ['Interruption is not confirmed yet.'],
      },
      sent: [
        'send "First", key-1',
        'stop response 1 and send "Do this first", key-2',
        'stop response 1, key-3',
      ],
      received: ['First (running)'],
      another: 'Send message',
      reloaded: {
        send: 'Stopping response (disabled)',
        messages: ['First', unanswered('Do this first')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      presses: { 'Try again': ['stop response 1 and send "Do this first", key-2'] },
    },
    'interrupt and send is refused, then Stop': {
      arrange: async (stage) => {
        await interrupted(() => notAdmitted(refusal(422, 'invalid_interrupt_request')))(stage);
        await stage.type('');
        await stage.stop();
      },
      sees: {
        send: 'Stopping response (disabled)',
        messages: ['First', 'Do this first: Not sent: Your message wasn’t sent. Please try again.'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: [
        'send "First", key-1',
        'stop response 1 and send "Do this first", key-2',
        'stop response 1, key-3',
      ],
      received: ['First (running)'],
      another: 'Send message',
      presses: { 'Restore to draft': [] },
    },

    // Saved by a tab of an older version. The page itself no longer steers.
    'a steering message without an answer is saved in the tab': {
      open: {
        before: (service) => {
          service.start(service.admitElsewhere('First'));
          const journal = agentTransportJournal(tabStorage(), VIEWER, 'agt_1');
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
        messages: ['First', unanswered('Also check the tests')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      received: ['First (running)'],
      another: 'Queue message',
      presses: { 'Try again': [] },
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
      presses: { 'Edit suggestion 1 before sending': [] },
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
        messages: [
          'Compare PostgreSQL and SQLite.',
          'Add explicit comparison criteria and explain the trade-offs.: Sent',
        ],
        sends: ['look up key-1'],
      },
      presses: { 'Edit suggestion 1 before sending': [] },
    },
    'an answer is accepted': {
      open: comparison,
      arrange: suggested(),
      sees: { messages: ['Compare PostgreSQL and SQLite.', `${suggestion}: Sent`] },
      sent: [`send "${suggestion}", key-1, as an answer`],
      received: ['Compare PostgreSQL and SQLite. (completed)', `${suggestion} (queued)`],
      another: 'Send message',
    },
    'an answer never arrived': {
      open: comparison,
      arrange: suggested(() => neverArrived),
      sees: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          unanswered('Add explicit comparison criteria and explain the trade-offs.'),
        ],
        actions: ['Edit suggestion 1 before sending', 'Try again', 'Copy message', 'Dismiss'],
        status: ['Awaiting confirmation.'],
      },
      sent: [`send "${suggestion}", key-1, as an answer`, 'look up key-1'],
      received: ['Compare PostgreSQL and SQLite. (completed)'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          unanswered('Add explicit comparison criteria and explain the trade-offs.'),
        ],
        actions: ['Edit suggestion 1 before sending', 'Try again', 'Copy message', 'Dismiss'],
        status: ['Awaiting confirmation.'],
        sends: ['look up key-1'],
      },
      presses: {
        'Edit suggestion 1 before sending': [],
        'Try again': [
          'look up key-1',
          'send "Add explicit comparison criteria and explain the trade-offs.", key-1, as an answer',
        ],
      },
    },
    'an answer is refused': {
      open: comparison,
      arrange: suggested(() => notAdmitted(refusal(422, 'invalid_response_input'))),
      sees: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          'Add explicit comparison criteria and explain the trade-offs.: Not sent: The Agent can’t take this message. It may be too long. Change it, then send it again.',
        ],
        actions: [
          'Edit suggestion 1 before sending',
          'Restore to draft',
          'Copy message',
          'Dismiss',
        ],
        status: ['Suggestion not sent. Try again.'],
      },
      sent: [`send "${suggestion}", key-1, as an answer`],
      received: ['Compare PostgreSQL and SQLite. (completed)'],
      another: 'Send message',
      presses: { 'Edit suggestion 1 before sending': [], 'Restore to draft': [] },
    },
    'an answer comes after the conversation moved on': {
      open: comparison,
      arrange: suggested(() => notAdmitted(refusal(409, 'agent_command_not_admissible'))),
      sees: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          'Add explicit comparison criteria and explain the trade-offs.: Not sent: The Agent didn’t take this message. Check its status and the conversation, then try again.',
        ],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: [`send "${suggestion}", key-1, as an answer`],
      received: ['Compare PostgreSQL and SQLite. (completed)'],
      another: 'Send message',
      presses: { 'Restore to draft': [] },
    },
    'an answer never arrived and a draft is written': {
      open: comparison,
      arrange: async (stage) => {
        await stage.type('My own words');
        await suggested(() => neverArrived)(stage);
      },
      sees: {
        box: 'My own words',
        send: 'Send message',
        messages: [
          'Compare PostgreSQL and SQLite.',
          unanswered('Add explicit comparison criteria and explain the trade-offs.'),
        ],
        actions: ['Edit suggestion 1 before sending', 'Try again', 'Copy message', 'Dismiss'],
        status: ['Awaiting confirmation.'],
        saved: 'My own words',
      },
      sent: [`send "${suggestion}", key-1, as an answer`, 'look up key-1'],
      received: ['Compare PostgreSQL and SQLite. (completed)'],
      another: 'Send message',
      reloaded: {
        box: 'My own words',
        send: 'Send message',
        messages: [
          'Compare PostgreSQL and SQLite.',
          unanswered('Add explicit comparison criteria and explain the trade-offs.'),
        ],
        actions: ['Edit suggestion 1 before sending', 'Try again', 'Copy message', 'Dismiss'],
        status: ['Awaiting confirmation.'],
        saved: 'My own words',
        sends: ['look up key-1'],
      },
      presses: {
        'Send message': ['send "My own words", key-2'],
        'Edit suggestion 1 before sending': [],
        'Try again': [
          'look up key-1',
          'send "Add explicit comparison criteria and explain the trade-offs.", key-1, as an answer',
        ],
      },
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
      presses: { 'Remove queued message 1': ['remove message 2, key-2'] },
    },
    'a message from another tab starts while one is on its way': {
      arrange: async (stage) => {
        stage.service.admitElsewhere('From another tab');
        await answered(() => noAnswerYet)(stage);
        await stage.start(0);
      },
      sees: { send: 'Stop response', messages: ['From another tab', 'Hello: Sending…'] },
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
      presses: { 'Remove queued message 1': ['remove message 2, key-2'] },
    },
    'nobody could ask for a message, and then the list names it': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.lookups.push(unavailable);
        stage.service.answers.push(answerLost);
        await stage.send('Second');
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
      },
      sent: [...twoSent, 'look up key-2', 'look up key-2'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-3'] },
    },
    'nobody could ask for a message, and then the list names the same text of another tab': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.lookups.push(unavailable);
        stage.service.answers.push(neverArrived);
        await stage.send('Second');
        stage.service.admitElsewhere('Second');
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        queue: ['Second'],
        actions: [
          'Try again',
          'Copy message',
          'Dismiss',
          'Edit queued message content',
          'Remove queued message 1',
        ],
      },
      sent: [...twoSent, 'look up key-2', 'look up key-2'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Awaiting confirmation: CMA had a problem on its side. Try again in a moment. “Dismiss” hides it here and does not take it back.',
        ],
        queue: ['Second'],
        actions: [
          'Try again',
          'Copy message',
          'Dismiss',
          'Edit queued message content',
          'Remove queued message 1',
        ],
        sends: ['look up key-2'],
      },
      presses: {
        'Try again': ['look up key-2', 'send "Second", key-2'],
        'Remove queued message 1': ['remove message 2, key-3'],
      },
    },
    'two tabs send the same text and the one of this tab never arrived': {
      arrange: async (stage) => {
        stage.service.admitElsewhere('Hello');
        await answered(() => neverArrived)(stage);
        await stage.start(0);
      },
      sees: {
        send: 'Stop response',
        messages: ['Hello', unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1', 'look up key-1', 'look up key-1'],
      received: ['Hello (running)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['Hello', unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1'] },
    },

    // Another Agent.
    'back from another Agent, a message was on its way': {
      arrange: async (stage) => {
        await answered(() => noAnswerYet)(stage);
        await stage.open('agt_2');
        await stage.open('agt_1');
      },
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1', 'look up key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'back from another Agent, a message never arrived': {
      arrange: async (stage) => {
        await answered(() => neverArrived)(stage);
        await stage.open('agt_2');
        await stage.open('agt_1');
      },
      sees: { messages: [unanswered('Hello')], actions: ['Try again', 'Copy message', 'Dismiss'] },
      sent: ['send "Hello", key-1', 'look up key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
    },
    'back from another Agent, a message was refused': {
      arrange: async (stage) => {
        await refused(422, 'invalid_response_input')(stage);
        await stage.open('agt_2');
        await stage.open('agt_1');
      },
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: [
          'Not sent: The Agent can’t take this message. It may be too long. Change it, then send it again.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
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
    },

    // The Sandbox.
    'the Sandbox is paused': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: (stage) => stage.type('Hello'),
      sees: { box: 'Hello', send: 'Send message', saved: 'Hello' },
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-1'] },
    },
    'the Sandbox is paused and a message is accepted': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: (stage) => stage.send('Hello'),
      sees: {
        queue: ['Hello'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        notes: ['Waiting for the Sandbox to start.'],
      },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      presses: { 'Remove queued message 1': ['remove message 1, key-2'] },
    },
    'the Sandbox is paused and a message never arrived': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: answered(() => neverArrived),
      sees: { messages: [unanswered('Hello')], actions: ['Try again', 'Copy message', 'Dismiss'] },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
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
    },
    'access is being rechecked, a draft is written': {
      arrange: async (stage) => {
        await stage.type('Hello');
        await stage.setAccess('rechecking');
      },
      sees: { box: 'Hello', editable: false, saved: 'Hello' },
      another: '-',
      reloaded: { box: 'absent', editable: false, send: 'absent', saved: 'Hello' },
    },
    'access is being rechecked while a message is on its way': {
      arrange: async (stage) => {
        await answered(() => noAnswerYet)(stage);
        await stage.setAccess('rechecking');
      },
      sees: { editable: false, messages: ['Hello: Sending…'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: '-',
      reloaded: { box: 'absent', editable: false, send: 'absent' },
    },
    'access is confirmed again, a message was on its way': {
      arrange: async (stage) => {
        await answered(() => noAnswerYet)(stage);
        await stage.setAccess('rechecking');
        await stage.setAccess('granted');
      },
      sees: { messages: ['Hello: Sending…'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message (disabled)',
      reloaded: { messages: ['Hello: Sent'], sends: ['look up key-1'] },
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
        messages: [
          'Not sent: The Agent can’t take this message. It may be too long. Change it, then send it again.',
        ],
        saved: 'Hello',
      },
      sent: ['send "Hello", key-1'],
      another: 'Send message',
      presses: { 'Send message': ['send "Hello", key-2'] },
    },
    'access is withdrawn while a message is unconfirmed': {
      arrange: async (stage) => {
        await answered(() => neverArrived)(stage);
        await stage.setAccess('withdrawn');
      },
      sees: { box: 'absent', editable: false, send: 'absent' },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: '-',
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
    },

    // The older protocol, which open tabs keep.
    'older protocol: a message is accepted': {
      open: older,
      arrange: (stage) => stage.send('Hello'),
      sees: { send: 'Stop response', messages: ['Hello: Sent'] },
      sent: ['send (older protocol) "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Stop response',
      reloaded: { messages: ['Hello: Sent'] },
    },
    'older protocol: a message is on its way': {
      open: older,
      arrange: answered(() => noAnswerYet),
      sees: { messages: ['Hello: Sending…'] },
      sent: ['send (older protocol) "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message (disabled)',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: CMA has this message, but the Agent has not started it yet. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
    },
    'older protocol: a message arrived but its answer was lost': {
      open: older,
      arrange: answered(() => answerLost),
      sees: {
        messages: [
          'Hello: Awaiting confirmation: CMA has this message, but the Agent has not started it yet. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send (older protocol) "Hello", key-1', 'look up key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: CMA has this message, but the Agent has not started it yet. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1'] },
    },
    'older protocol: refused, not admissible': {
      open: older,
      arrange: refused(409, 'agent_not_ready'),
      sees: {
        messages: [
          'Hello: Not sent: The Agent can’t take messages right now. Check its status, then try again.',
        ],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send (older protocol) "Hello", key-1'],
      another: 'Send message',
      presses: { 'Restore to draft': [] },
    },
    'older protocol: too many requests': {
      open: older,
      arrange: refused(429, 'rate_limited', 40),
      sees: {
        messages: [
          'Hello: Not sent: Too many requests in a short time. Wait a moment, then try again.',
        ],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send (older protocol) "Hello", key-1'],
      another: 'Send message',
      presses: { 'Restore to draft': [] },
    },
    'older protocol: offline before a message is sent': {
      open: older,
      arrange: async (stage) => {
        await stage.setOffline(true);
        await stage.send('Hello');
      },
      sees: {
        messages: [
          'Hello: Not sent: The request was interrupted. Check the current status and try again.',
        ],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      another: 'Send message',
      reloaded: { box: 'absent', editable: false, send: 'absent' },
      presses: { 'Restore to draft': [] },
    },
    'older protocol: back from another Agent, a message was on its way': {
      open: older,
      arrange: async (stage) => {
        await answered(() => noAnswerYet)(stage);
        await stage.open('agt_2');
        await stage.open('agt_1');
      },
      sees: {
        messages: [
          'Hello: Awaiting confirmation: CMA has this message, but the Agent has not started it yet. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send (older protocol) "Hello", key-1', 'look up key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Hello: Awaiting confirmation: CMA has this message, but the Agent has not started it yet. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1'] },
    },
    'older protocol: an answer never arrived': {
      open: { ...older, ...comparison },
      arrange: suggested(() => neverArrived),
      sees: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          unanswered('Add explicit comparison criteria and explain the trade-offs.'),
        ],
        actions: ['Edit suggestion 1 before sending', 'Try again', 'Copy message', 'Dismiss'],
        status: ['Awaiting confirmation.'],
      },
      sent: [`send (older protocol) "${suggestion}", key-1`, 'look up key-1'],
      received: ['Compare PostgreSQL and SQLite. (completed)'],
      another: 'Send message',
      reloaded: {
        messages: [
          'Compare PostgreSQL and SQLite.',
          unanswered('Add explicit comparison criteria and explain the trade-offs.'),
        ],
        actions: ['Edit suggestion 1 before sending', 'Try again', 'Copy message', 'Dismiss'],
        status: ['Awaiting confirmation.'],
        sends: ['look up key-1'],
      },
      presses: {
        'Edit suggestion 1 before sending': [],
        'Try again': [
          'look up key-1',
          'send (older protocol) "Add explicit comparison criteria and explain the trade-offs.", key-1',
        ],
      },
    },

    // The page of an Agent that somebody shared.
    'shared Agent: a message is accepted': {
      open: shared,
      arrange: (stage) => stage.send('Hello'),
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'shared Agent: a message is on its way': {
      open: shared,
      arrange: answered(() => noAnswerYet),
      sees: { messages: ['Hello: Sending…'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message (disabled)',
      reloaded: { messages: ['Hello: Sent'], sends: ['look up key-1'] },
    },
    'shared Agent: a message arrived but its answer was lost': {
      open: shared,
      arrange: answered(() => answerLost),
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1', 'look up key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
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
    },
    'shared Agent: a message arrived, its answer was lost, and it is written again after a reload':
      {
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
    },
    'shared Agent: a message never arrived': {
      open: shared,
      arrange: answered(() => neverArrived),
      sees: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-1'],
      },
      presses: { 'Try again': ['look up key-1', 'send "Hello", key-1'] },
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
    },
    'shared Agent: a message waits behind the response': {
      open: shared,
      arrange: withQueued,
      sees: { send: 'Stop response', messages: ['First', 'Second: Sent'] },
      sent: ['send "First", key-1', 'send "Second", key-2'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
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
      presses: { 'Restore to draft': [] },
    },
    'shared Agent on the older protocol: a message is accepted': {
      open: { shared: true, protocol: 'v1' },
      arrange: (stage) => stage.send('Hello'),
      sees: {},
      sent: ['send (shared page) "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'shared Agent on the older protocol: a message arrived but its answer was lost': {
      open: { shared: true, protocol: 'v1' },
      arrange: answered(() => answerLost),
      sees: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send (shared page) "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      presses: { 'Try again': ['send (shared page) "Hello", key-1'] },
    },
    'shared Agent on the older protocol: a message never arrived': {
      open: { shared: true, protocol: 'v1' },
      arrange: answered(() => neverArrived),
      sees: {
        messages: [unanswered('Hello')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send (shared page) "Hello", key-1'],
      another: 'Send message',
      presses: { 'Try again': ['send (shared page) "Hello", key-1'] },
    },
    'shared Agent on the older protocol: refused, invalid text': {
      open: { shared: true, protocol: 'v1' },
      arrange: refused(422, 'invalid_agent_request'),
      sees: { box: 'Hello', send: 'Send message', messages: [`Not sent: ${MESSAGE_REFUSED}`] },
      sent: ['send (shared page) "Hello", key-1'],
      another: 'Send message',
      reloaded: {
        messages: [`Hello: Not sent: ${MESSAGE_REFUSED}`],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      presses: { 'Send message': ['send (shared page) "Hello", key-2'] },
    },

    'the Sandbox starts for a waiting message': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: startingWith(starting),
      sees: { messages: ['Hello: Sent'], status: ['Resuming — this can take a few minutes'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
    },
    'the Sandbox did not start for a waiting message': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: startingWith(starting, startFailed),
      sees: {
        queue: ['Hello'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        notes: ['The Sandbox did not start. Trying again.'],
      },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      presses: { 'Remove queued message 1': ['remove message 1, key-2'] },
    },
    'the Sandbox starts again after a failed start': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: startingWith(starting, startFailed, starting),
      sees: {
        queue: ['Hello'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        notes: ['The Sandbox did not start. Trying again.'],
      },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      reloaded: { messages: ['Hello: Sent'], status: ['Resuming — this can take a few minutes'] },
      presses: { 'Remove queued message 1': ['remove message 1, key-2'] },
    },
    'the Sandbox runs after a failed start': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: startingWith(starting, startFailed, starting, () => sandboxFixture()),
      sees: { messages: ['Hello: Sent'] },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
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
    },
    'the connections are checked before a message is sent': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: async (stage) => {
        vi.mocked(connectionClient.check).mockReturnValue(new Promise(() => {}));
        await stage.send('Hello');
      },
      sees: { box: 'Hello', saved: 'Hello' },
      // A changed text ends the press, so the button waits for the next one.
      another: 'Send message',
    },
    'the text is changed while the connections are checked': {
      open: sandbox(() => sandboxFixture('paused')),
      arrange: async (stage) => {
        vi.mocked(connectionClient.check).mockReturnValueOnce(new Promise(() => {}));
        await stage.send('Hello');
        await stage.type('Hello there');
      },
      sees: {
        box: 'Hello there',
        send: 'Send message',
        status: [
          'Your message wasn’t sent, because you changed it. Send it again when it is ready.',
        ],
        saved: 'Hello there',
      },
      another: 'Send message',
      reloaded: { box: 'Hello there', send: 'Send message', saved: 'Hello there' },
      presses: { 'Send message': ['send "Hello there", key-1'] },
    },
    'the account cannot be read three times when a message is sent': {
      arrange: async (stage) => {
        await withoutAccount(stage, () => stage.send('Hello'));
      },
      sees: {
        box: 'Hello',
        send: 'Send message',
        messages: ['Not sent: CMA had a problem on its side. Try again in a moment.'],
        actions: ['Refresh queue'],
        saved: 'Hello',
      },
      another: 'Send message',
      reloaded: {
        box: 'Hello',
        send: 'Send message',
        messages: ['Not sent: CMA had a problem on its side. Try again in a moment.'],
        saved: 'Hello',
      },
      presses: { 'Send message': ['send "Hello", key-1'], 'Refresh queue': [] },
    },
    'somebody else has signed in before a lost message is looked up': {
      arrange: async (stage) => {
        await answered(() => neverArrived)(stage);
        stage.service.state.viewer = 'another-person';
      },
      sees: { messages: [unanswered('Hello')], actions: ['Try again', 'Copy message', 'Dismiss'] },
      sent: ['send "Hello", key-1', 'look up key-1'],
      another: 'Send message',
      reloaded: {
        box: 'absent',
        editable: false,
        send: 'absent',
        actions: ['Try again'],
        status: ['Agent unavailableYour sign-in changed. Open the Agent again to continue.'],
      },
      presses: { 'Try again': [] },
    },
    'Stop is pressed while a message is on its way': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.answers.push(noAnswerYet);
        await stage.send('Second');
        await stage.type('');
        await stage.stop();
      },
      sees: { send: 'Stopping response (disabled)', messages: ['First', 'Second: Sending…'] },
      sent: ['send "First", key-1', 'send "Second", key-2', 'stop response 1, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Send message (disabled)',
      reloaded: {
        send: 'Stopping response (disabled)',
        messages: ['First', 'Second: Sent'],
        sends: ['look up key-2'],
      },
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
        messages: ['First', 'Continue', unanswered('Continue')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'stop response 1 and send "Continue", key-2'],
      received: ['First (completed)', 'Continue (completed)'],
      another: 'Send message',
      presses: { 'Try again': [] },
    },
    // The running text can belong to either of two equal messages until the server names its command.
    'a message lost its answer and runs, and interrupt and send with the same text never arrived': {
      arrange: async (stage) => {
        await whileRunning(stage);
        // The list would name the first one before the press, and then nothing is in doubt.
        stage.service.state.list = () => new Promise(() => {});
        stage.service.state.lookups.push(unavailable);
        stage.service.answers.push(answerLost);
        await stage.send('Continue');
        await stage.chooseInterrupt();
        stage.service.state.interruptions.push(neverArrived);
        await stage.send('Continue');
        await stage.finish(0);
        await stage.start(1);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Continue', unanswered('Continue')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: [
        'send "First", key-1',
        'send "Continue", key-2',
        'look up key-2',
        'stop response 1 and send "Continue", key-3',
        'look up key-2',
      ],
      received: ['First (completed)', 'Continue (running)'],
      another: 'Interrupt with message',
      presses: {
        'Try again': [
          'stop response 1 and send "Continue", key-3',
          'send "Continue", key-4, after turn 1',
        ],
      },
    },
    // Putting the first one away proves nothing about the running text, so the other one stays.
    'the first of these two is put away': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = () => new Promise(() => {});
        stage.service.state.lookups.push(unavailable, unavailable);
        stage.service.answers.push(answerLost);
        await stage.send('Continue');
        await stage.chooseInterrupt();
        stage.service.state.interruptions.push(neverArrived);
        await stage.send('Continue');
        await stage.press('Dismiss', 1);
        await stage.finish(0);
        await stage.start(1);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Continue', unanswered('Continue')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: [
        'send "First", key-1',
        'send "Continue", key-2',
        'look up key-2',
        'stop response 1 and send "Continue", key-3',
      ],
      received: ['First (completed)', 'Continue (running)'],
      another: 'Interrupt with message',
      presses: { 'Try again': [] },
    },
    // The page still knows that the first one can be the running text.
    'interrupt and send is put away without an answer, and the same text never arrives after that':
      {
        arrange: async (stage) => {
          await whileRunning(stage);
          // The list would name the first one before the second press, and then nothing is in doubt.
          stage.service.state.list = () => new Promise(() => {});
          await stage.chooseInterrupt();
          stage.service.state.interruptions.push(answerLost, neverArrived);
          await stage.send('Continue');
          await stage.press('Dismiss');
          await stage.send('Continue');
          await stage.finish(0);
          await stage.start(1);
        },
        sees: {
          send: 'Stop response',
          messages: ['First', 'Continue', unanswered('Continue')],
          actions: ['Try again', 'Copy message', 'Dismiss'],
        },
        sent: [
          'send "First", key-1',
          'stop response 1 and send "Continue", key-2',
          'stop response 1 and send "Continue", key-3',
        ],
        received: ['First (completed)', 'Continue (running)'],
        another: 'Interrupt with message',
        presses: { 'Try again': [] },
      },
    // The server cannot look up an interruption without sending it. So both wait for the person.
    'interrupt and send goes out twice with the same text, and only the second one arrives': {
      arrange: async (stage) => {
        await whileRunning(stage);
        await stage.chooseInterrupt();
        stage.service.state.interruptions.push(neverArrived, answerLost);
        await stage.send('Continue');
        await stage.send('Continue');
        await stage.finish(0);
        await stage.start(1);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Continue', unanswered('Continue'), unanswered('Continue')],
        actions: ['Try again', 'Copy message', 'Dismiss', 'Try again', 'Copy message', 'Dismiss'],
      },
      sent: [
        'send "First", key-1',
        'stop response 1 and send "Continue", key-2',
        'stop response 1 and send "Continue", key-3',
      ],
      received: ['First (completed)', 'Continue (running)'],
      another: 'Interrupt with message',
      presses: { 'Try again (1)': [], 'Try again (2)': [] },
    },
    // The text is there, but nobody could say whose it is. The next list brings the next question.
    'a message lost its answer and runs, and nobody could ask for it at first': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = () => new Promise(() => {});
        stage.service.state.lookups.push(unavailable, unavailable);
        stage.service.answers.push(answerLost);
        await stage.send('Second');
        await stage.finish(0);
        await stage.start(1);
        stage.service.state.list = undefined;
        await stage.wait(60_000);
      },
      sees: { send: 'Stop response', messages: ['First', 'Second'] },
      sent: [...twoSent, 'look up key-2', 'look up key-2', 'look up key-2'],
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
    },
    // What a person hears when the browser or a look at the status fails.
    'the browser cannot save that a message was accepted': {
      arrange: unsaved,
      sees: {
        messages: ['Hello: Sent'],
        actions: ['Dismiss error'],
        status: ['This browser couldn’t save what became of your message. Keep this page open.'],
      },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      reloaded: {
        messages: ['Hello: Sent'],
        actions: ['Dismiss error'],
        status: ['This browser couldn’t save what became of your message. Keep this page open.'],
        sends: ['look up key-1'],
      },
    },
    // The record still says that the message is on its way. A person can ask too, and nothing goes out
    // again without an answer.
    'the browser cannot save that a message was accepted, and a look-up has no answer yet': {
      arrange: async (stage) => {
        await unsaved(stage);
        stage.service.state.lookups.push(() => new Promise(() => {}));
      },
      sees: {
        messages: ['Hello: Sent'],
        actions: ['Dismiss error'],
        status: ['This browser couldn’t save what became of your message. Keep this page open.'],
      },
      sent: ['send "Hello", key-1'],
      received: ['Hello (queued)'],
      another: 'Send message',
      reloaded: {
        messages: [unanswered('Hello')],
        actions: ['Dismiss error', 'Try again', 'Copy message', 'Dismiss'],
        status: ['This browser couldn’t save what became of your message. Keep this page open.'],
        sends: ['look up key-1'],
      },
    },
  },
  /** Messages that wait, their edits and removals, and those that need a look. */
  waiting: {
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
      presses: { 'Queue message': ['send "Second", key-2'] },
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
      presses: { 'Remove queued message 1': ['remove message 2, key-3'] },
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
      presses: {
        'Remove queued message 1': ['remove message 2, key-4'],
        'Remove queued message 2': ['remove message 3, key-4'],
      },
    },
    'the first of two waiting messages is removed': {
      arrange: async (stage) => {
        await withTwoQueued(stage);
        await stage.press('Remove queued message 1');
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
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
      presses: { 'Remove queued message 1': ['remove message 3, key-5'] },
    },
    'a message behind the response never arrived': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.answers.push(neverArrived);
        await stage.send('Second');
      },
      sees: {
        send: 'Stop response',
        messages: ['First', unanswered('Second')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2', 'look up key-2'],
      received: ['First (running)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First', unanswered('Second')],
        actions: ['Try again', 'Copy message', 'Dismiss'],
        sends: ['look up key-2'],
      },
      presses: { 'Try again': ['look up key-2', 'send "Second", key-2'] },
    },
    'a message waits, and the page has not read the conversation yet': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.state.conversation = new Promise(() => {});
        await stage.reload();
      },
      sees: {
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Remove queued message 1 (disabled)'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Send message',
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
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'an edit is on its way': {
      arrange: edited(() => noAnswerYet),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit (disabled)'],
        notes: openEdit,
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
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
    },
    'an edit arrived but its answer was lost': {
      arrange: edited(() => answerLost),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second, edited'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second, edited (queued)'],
      another: 'Queue message',
      presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    },
    'an edit never arrived': {
      arrange: edited(() => neverArrived),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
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
        actions: ['Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
    },
    'an edit came too late': {
      arrange: edited(() => notAdmitted(refusal(409, 'queued_input_not_admitted'))),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1',
          'Copy edit',
          'Dismiss draft',
        ],
        notes: lateEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'an edit met a conflict': {
      arrange: edited(() => notAdmitted(refusal(409, 'queued_input_conflict'))),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    },
    'an edit met too many requests': {
      arrange: edited(() => notAdmitted(refusal(429, 'rate_limited', 40))),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit (disabled)',
          'Dismiss draft',
          'Remove queued message 1 (disabled)',
        ],
        status: [
          'This edit was not applied. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.',
        ],
        notes: refusedEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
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
    },
    'a removal is on its way': {
      arrange: removed(() => noAnswerYet),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Remove queued message 1 (disabled)'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      reloaded: { send: 'Stop response', messages: ['First'] },
    },
    'a removal never arrived': {
      arrange: removed(() => neverArrived),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
          'Retry removal',
        ],
        status: [removalUnconfirmed],
      },
      sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry removal': ['remove message 2, key-3'] },
    },
    'a removal came too late': {
      arrange: removed(() =>
        notAdmitted(refusal(409, 'queued_response_cancellation_not_admitted')),
      ),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed, because it has changed or no longer waits. Check it before you try again.',
        ],
      },
      sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'a waiting message expired': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.expire(stage.service.admitted[1]!);
        await stage.wait(30_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },

    'an edit has no known answer and the message expired': {
      arrange: async (stage) => {
        await edited(() => answerLost)(stage);
        stage.service.expire(stage.service.admitted[1]!);
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second, edited: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second, edited (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'the run of a message is lost': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.lose(stage.service.admitted[0]!);
        await stage.wait(60_000);
      },
      sees: {
        messages: [
          'First',
          'First: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
        ],
        actions: ['Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1'],
      received: ['First (lost)'],
      another: 'Send message',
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
        messages: [
          'First',
          'First: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1'],
      received: ['First (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'a message needs a review before the conversation shows it': {
      arrange: async (stage) => {
        await stage.send('Hello');
        stage.service.park(stage.service.admitted[0]!);
        await stage.wait(60_000);
      },
      sees: {
        messages: ['Hello: Needs review: “Dismiss” hides it here and does not take it back.'],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: ['send "Hello", key-1'],
      received: ['Hello (parked)'],
      another: 'Send message',
      presses: { 'Refresh status': [] },
    },
    'a message from another tab needs a review': {
      open: {
        before: (service) => service.park(service.admitElsewhere('From another tab')),
      },
      sees: {
        messages: [
          'Previously submitted message: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Dismiss'],
      },
      received: ['From another tab (parked)'],
      another: 'Send message',
      presses: { 'Refresh status': [] },
    },
    // This page has never had the text, so there is nothing to restore or to copy.
    'a message from another tab expires after its review': {
      open: {
        before: (service) => service.park(service.admitElsewhere('From another tab')),
      },
      arrange: async (stage) => {
        stage.service.expire(stage.service.admitted[0]!);
        await stage.wait(60_000);
      },
      sees: {
        messages: ['Previously submitted message: Expired before starting'],
        actions: ['Dismiss'],
      },
      received: ['From another tab (expired)'],
      another: 'Send message',
    },

    // The status of a message that waits no longer cannot be read.
    'the status of a message cannot be read': {
      arrange: withoutStatus(() => refusal(503, 'response_unavailable')),
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Message status could not be confirmed. Refresh status.: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'the server does not know a message any more': {
      arrange: withoutStatus(() => refusal(404, 'response_not_found')),
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
        ],
        actions: ['Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
    },
    'another tab removes a waiting message': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.removeElsewhere(stage.service.admitted[1]!);
        await stage.wait(15_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Cancelled before it started'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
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
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Cancelled before it started'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: ['send "First", key-1', 'send "Second", key-2', 'look up key-2'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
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
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed, because it has changed or no longer waits. Check it before you try again.',
        ],
      },
      sent: ['send "First", key-1', 'send "Second", key-2', 'remove message 2, key-3'],
      received: ['First (running)', 'Second, from another tab (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    // Before its first list the page knows the message as this tab saved it, with that revision.
    'a message is removed right after a reload': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.state.list = () => new Promise(() => {});
        await stage.reload();
        await stage.press('Remove queued message 1');
      },
      sees: { send: 'Stop response', messages: ['First'] },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
    },
    'a removal right after a reload met a change in another tab': {
      arrange: async (stage) => {
        await withQueued(stage);
        const { list } = stage.service.state;
        stage.service.state.list = () => new Promise(() => {});
        stage.service.editElsewhere(stage.service.admitted[1]!, 'Second, from another tab');
        await stage.reload();
        await stage.press('Remove queued message 1');
        stage.service.state.list = list;
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second, from another tab'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed, because it has changed or no longer waits. Check it before you try again.',
        ],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second, from another tab (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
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
          'Edit queued message content (disabled)',
          'Remove queued message 1',
          'Copy edit',
          'Dismiss draft',
        ],
        notes: lateEdit,
      },
      sent: [
        'send "First", key-1',
        'send "Second", key-2',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second, from another tab (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    // Every state of a waiting message, with and without an open change, and what becomes of it.
    'a message waits and the list cannot be read': {
      arrange: async (stage) => {
        await withQueued(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Refresh queue', 'Edit queued message content', 'Remove queued message 1'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [], 'Remove queued message 1': ['remove message 2, key-3'] },
    },
    'a message waits and the list has no answer yet': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.state.list = () => new Promise(() => {});
        await stage.wait(15_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-3'] },
    },
    'a waiting message starts and the list cannot be read': {
      arrange: async (stage) => {
        await withQueued(stage);
        await started(stage);
        await unlisted(stage);
      },
      sees: { send: 'Stop response', messages: ['First', 'Second'], actions: ['Refresh queue'] },
      sent: twoSent,
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [] },
    },
    'a waiting message expired and the list cannot be read': {
      arrange: async (stage) => {
        await withQueued(stage);
        await expired(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Refresh queue'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [], 'Refresh queue': [] },
    },
    'a waiting message needs a review': {
      arrange: async (stage) => {
        await withQueued(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'an edit is on its way and the reply goes on': {
      arrange: async (stage) => {
        await edited(() => noAnswerYet)(stage);
        await saysMore(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit (disabled)'],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second, edited (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second, edited'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
    },
    'an edit is on its way and the list cannot be read': {
      arrange: async (stage) => {
        await edited(() => noAnswerYet)(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
        ],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second, edited (queued)'],
      another: 'Queue message',
      presses: {
        'Refresh queue': [],
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
      },
    },
    'an edit is on its way and the original message starts': {
      arrange: async (stage) => {
        await edited(() => notAdmitted('nothing'))(stage);
        await started(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second'],
        actions: ['Copy edit', 'Dismiss draft'],
        status: ['Draft retained'],
        notes: lateEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First', 'Second'],
        actions: ['Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
    },
    'an edit is on its way and the message expired': {
      arrange: async (stage) => {
        await edited(() => notAdmitted('nothing'))(stage);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: unknownEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'an edit is on its way and the message needs a review': {
      arrange: async (stage) => {
        await edited(() => notAdmitted('nothing'))(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Needs review',
          'Edit awaiting confirmation',
          '[Second, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Refresh status': [],
      },
    },
    'an edit never arrived and the list cannot be read': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
        ],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Refresh queue': [],
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
      },
    },
    'an edit never arrived and the list has no answer yet': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.state.list = () => new Promise(() => {});
        await stage.wait(15_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    },
    'an edit arrived but its answer was lost, and the message starts': {
      arrange: async (stage) => {
        await edited(() => answerLost)(stage);
        await started(stage);
      },
      sees: { send: 'Stop response', messages: ['First', 'Second, edited'] },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (completed)', 'Second, edited (running)'],
      another: 'Queue message',
    },
    'an edit never arrived and the message expired': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: unknownEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'an edit never arrived, the message expired, and the list cannot be read': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.state.list = unavailable;
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: [
          'Restore to draft',
          'Copy message',
          'Dismiss',
          'Refresh queue',
          'Copy edit',
          'Dismiss draft',
        ],
        notes: unknownEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [], 'Refresh queue': [] },
    },
    'an edit never arrived and another tab removes the message': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.removeElsewhere(stage.service.admitted[1]!);
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Cancelled before it started'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: unknownEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'an edit never arrived and the message needs a review': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Needs review',
          'Edit awaiting confirmation',
          '[Second, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Refresh status': [],
      },
    },
    'an edit never arrived and the message needs a review while it runs': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        await started(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second',
          'Second: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (completed)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'an edit never arrived and the status of its message cannot be read': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.state.status = unavailable;
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Message status could not be confirmed. Refresh status.',
          'Edit awaiting confirmation',
          '[Second, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Refresh status': [],
      },
    },
    'an edit met a conflict, and so did its repetition': {
      arrange: async (stage) => {
        await edited(() => notAdmitted(refusal(409, 'queued_input_conflict')))(stage);
        stage.service.state.changes.push(notAdmitted(refusal(409, 'queued_input_conflict')));
        await stage.press('Retry edit');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [
        ...twoSent,
        'change message 2 to "Second, edited", key-3',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    },
    'a removal is on its way and the reply goes on': {
      arrange: async (stage) => {
        await removed(() => noAnswerYet)(stage);
        await saysMore(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Remove queued message 1 (disabled)'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      reloaded: { send: 'Stop response', messages: ['First'] },
    },
    'a removal is on its way and the list cannot be read': {
      arrange: async (stage) => {
        await removed(() => noAnswerYet)(stage);
        await unlisted(stage);
      },
      sees: { send: 'Stop response', messages: ['First'], actions: ['Refresh queue'] },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [] },
    },
    'a removal is on its way and the message starts': {
      arrange: async (stage) => {
        await removed(() => notAdmitted('nothing'))(stage);
        await started(stage);
      },
      sees: { send: 'Stop response', messages: ['First', 'Second'] },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
    },
    'a removal is on its way and the message expired': {
      arrange: async (stage) => {
        await removed(() => notAdmitted('nothing'))(stage);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'a removal is on its way and the message needs a review': {
      arrange: async (stage) => {
        await removed(() => notAdmitted('nothing'))(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: This message was not removed. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'a removal arrived but its answer was lost': {
      arrange: async (stage) => {
        await removed(() => answerLost)(stage);
        await stage.wait(15_000);
      },
      sees: { send: 'Stop response', messages: ['First'] },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
    },
    'a removal arrived, its answer was lost, and the list cannot be read': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.state.changes.push(answerLost);
        stage.service.state.list = unavailable;
        await stage.press('Remove queued message 1');
        await stage.wait(60_000);
      },
      sees: { send: 'Stop response', messages: ['First'], actions: ['Refresh queue'] },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [] },
    },
    'a removal never arrived and the list cannot be read': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
          'Retry removal',
        ],
        status: [removalUnconfirmed],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [], 'Retry removal': ['remove message 2, key-3'] },
    },
    'a removal never arrived and the list has no answer yet': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        stage.service.state.list = () => new Promise(() => {});
        await stage.wait(15_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
          'Retry removal',
        ],
        status: [removalUnconfirmed],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry removal': ['remove message 2, key-3'] },
    },
    'a removal never arrived and the message starts': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        await started(stage);
      },
      sees: { send: 'Stop response', messages: ['First', 'Second'] },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
    },
    'a removal never arrived and the message expired': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'a removal never arrived and the message needs a review': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: This message was not removed. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'a removal never arrived and the status of its message cannot be read': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        stage.service.state.status = unavailable;
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Retry removal', 'Refresh status'],
        status: [removalUnconfirmed],
        notes: ['Message status could not be confirmed. Refresh status.'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Retry removal': ['remove message 2, key-3'], 'Refresh status': [] },
    },
    'a removal met a conflict, and so did its repetition': {
      arrange: async (stage) => {
        const conflict = () => notAdmitted(refusal(409, 'queued_response_cancellation_conflict'));
        await removed(conflict)(stage);
        stage.service.state.changes.push(conflict());
        await stage.press('Retry removal');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
          'Retry removal',
        ],
        status: [removalUnconfirmed],
      },
      sent: [...twoSent, 'remove message 2, key-3', 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry removal': ['remove message 2, key-3'] },
    },
    // What an edit or a removal says that the server or the page has refused.
    'an edit met too many requests, and the time has passed': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        await stage.wait(45_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.',
        ],
        notes: refusedEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-4'],
        'Remove queued message 1': ['remove message 2, key-4'],
      },
    },
    'an edit met too many requests and is repeated': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        await stage.wait(45_000);
        await stage.press('Retry edit');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second, edited'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
      },
      sent: [
        ...twoSent,
        'change message 2 to "Second, edited", key-3',
        'change message 2 to "Second, edited", key-4',
      ],
      received: ['First (running)', 'Second, edited (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-5'] },
    },
    'an edit met too many requests, and another tab changes the message': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        stage.service.editElsewhere(stage.service.admitted[1]!, 'Second, from another tab');
        await stage.wait(45_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second, from another tab'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC. This message has changed since your edit. Compare the two before you try again.',
        ],
        notes: refusedEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second, from another tab (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-4'],
        'Remove queued message 1': ['remove message 2, key-4'],
      },
    },
    'an edit met too many requests, and the message is removed': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        await stage.wait(45_000);
        await stage.press('Remove queued message 1');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        actions: ['Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3', 'remove message 2, key-4'],
      received: ['First (running)', 'Second (cancelled)'],
      another: 'Queue message',
    },
    'an edit met too many requests, and the message starts': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        await started(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second'],
        actions: ['Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
    },
    'an edit met too many requests, and the message expired': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'an edit met too many requests, and the list cannot be read': {
      arrange: async (stage) => {
        await edited(tooMany)(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.',
        ],
        notes: refusedEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Refresh queue': [],
        'Retry edit': ['change message 2 to "Second, edited", key-4'],
        'Remove queued message 1': ['remove message 2, key-4'],
      },
    },
    'the sign-in expired when an edit was saved': {
      arrange: async (stage) => {
        await edited(() => notAdmitted(refusal(401, 'session_renewal_required')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. Your sign-in has expired. Reload the page to sign in again.',
        ],
        notes: refusedEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-4'],
        'Remove queued message 1': ['remove message 2, key-4'],
      },
    },
    'the account may not edit': {
      arrange: async (stage) => {
        await edited(() => notAdmitted(refusal(403, 'response_forbidden')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: ['This edit was not applied. You do not have access to this Agent.'],
        notes: refusedEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-4'],
        'Remove queued message 1': ['remove message 2, key-4'],
      },
    },
    'the Agent cannot be reached when an edit is saved': {
      arrange: async (stage) => {
        await edited(() => notAdmitted(refusal(404, 'response_not_found')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. You can’t reach this Agent right now. Check your access, then try again.',
        ],
        notes: refusedEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-4'],
        'Remove queued message 1': ['remove message 2, key-4'],
      },
    },
    'an edit is refused for its text': {
      arrange: async (stage) => {
        await edited(() => notAdmitted(refusal(422, 'invalid_queued_input_request')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1',
          'Copy edit',
          'Dismiss draft',
        ],
        notes: [
          'Unapplied edit',
          '[Second, edited]',
          'This edit was not applied. The Agent can’t take this text. It may be too long.',
        ],
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'an edit met a key conflict': {
      arrange: async (stage) => {
        await edited(() => notAdmitted(refusal(422, 'agent_command_key_conflict')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1',
          'Copy edit',
          'Dismiss draft',
        ],
        notes: unknownEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'the account cannot be read when an edit is saved': {
      arrange: async (stage) => {
        await withQueued(stage);
        await withoutAccount(stage, () => stage.editQueued(1, 'Second, edited'));
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. CMA had a problem on its side. Try again in a moment.',
        ],
        notes: refusedEdit,
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. CMA had a problem on its side. Try again in a moment.',
        ],
        notes: refusedEdit,
      },
      presses: {
        'Refresh queue': [],
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Remove queued message 1': ['remove message 2, key-3'],
      },
    },
    'offline before an edit is saved': {
      arrange: async (stage) => {
        await withQueued(stage);
        await stage.setOffline(true);
        await stage.editQueued(1, 'Second, edited');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. CMA could not be reached. Check your connection, then try again.',
        ],
        notes: refusedEdit,
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: { box: 'absent', editable: false, send: 'absent' },
      presses: { 'Retry edit': [], 'Remove queued message 1': [] },
    },
    'offline before an edit is saved, then online': {
      arrange: async (stage) => {
        await withQueued(stage);
        await stage.setOffline(true);
        await stage.editQueued(1, 'Second, edited');
        await stage.settle(5000);
        await stage.setOffline(false);
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. CMA could not be reached. Check your connection, then try again.',
        ],
        notes: refusedEdit,
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Remove queued message 1': ['remove message 2, key-3'],
      },
    },
    'an edit never arrived, and its repetition met too many requests': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.state.changes.push(tooMany());
        await stage.press('Retry edit');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit (disabled)'],
        status: [
          "We couldn't confirm that this message was edited. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.",
        ],
        notes: openEdit,
      },
      sent: [
        ...twoSent,
        'change message 2 to "Second, edited", key-3',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
    },
    'an edit never arrived, and the account cannot be read at its repetition': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        await withoutAccount(stage, () => stage.press('Retry edit'));
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
        ],
        status: [
          "We couldn't confirm that this message was edited. CMA had a problem on its side. Try again in a moment.",
        ],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [
          "We couldn't confirm that this message was edited. CMA had a problem on its side. Try again in a moment.",
        ],
        notes: openEdit,
      },
      presses: {
        'Refresh queue': [],
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
      },
    },
    'a removal met too many requests': {
      arrange: async (stage) => {
        await removed(tooMany)(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1 (disabled)'],
        status: [
          'This message was not removed. It may still be sent. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.',
        ],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
    },
    'a removal met too many requests, and the time has passed': {
      arrange: async (stage) => {
        await removed(tooMany)(stage);
        await stage.wait(45_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed. It may still be sent. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.',
        ],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'a removal met too many requests and is put away': {
      arrange: async (stage) => {
        await removed(tooMany)(stage);
        await stage.press('Dismiss');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'the account may not remove a message': {
      arrange: async (stage) => {
        await removed(() => notAdmitted(refusal(403, 'response_forbidden')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed. It may still be sent. You do not have access to this Agent.',
        ],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'a removal met a key conflict': {
      arrange: async (stage) => {
        await removed(() => notAdmitted(refusal(422, 'agent_command_key_conflict')))(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [removalUnconfirmed],
      },
      sent: [...twoSent, 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-4'] },
    },
    'the account cannot be read when a message is removed': {
      arrange: async (stage) => {
        await withQueued(stage);
        await withoutAccount(stage, () => stage.press('Remove queued message 1'));
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content',
          'Dismiss',
          'Remove queued message 1',
        ],
        status: [
          'This message was not removed. It may still be sent. CMA had a problem on its side. Try again in a moment.',
        ],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed. It may still be sent. CMA had a problem on its side. Try again in a moment.',
        ],
      },
      presses: { 'Refresh queue': [], 'Remove queued message 1': ['remove message 2, key-3'] },
    },
    'a reload cuts off an edit before it leaves': {
      ...cutOff((stage) => stage.editQueued(1, 'Second, edited'), withQueued),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Dismiss draft',
          'Remove queued message 1',
        ],
        status: [
          'This edit was not applied. CMA could not be reached. Check your connection, then try again.',
        ],
        notes: refusedEdit,
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Remove queued message 1': ['remove message 2, key-3'],
      },
    },
    'a reload cuts off "Retry edit" before it leaves': {
      ...cutOff(
        (stage) => stage.press('Retry edit'),
        edited(() => neverArrived),
      ),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: [editUnconfirmed],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Retry edit': ['change message 2 to "Second, edited", key-3'] },
    },
    'a reload cuts off a removal before it leaves': {
      ...cutOff((stage) => stage.press('Remove queued message 1'), withQueued),
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed. It may still be sent. CMA could not be reached. Check your connection, then try again.',
        ],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Remove queued message 1': ['remove message 2, key-3'] },
    },
    'offline before a message is removed': {
      arrange: async (stage) => {
        await withQueued(stage);
        await stage.setOffline(true);
        await stage.press('Remove queued message 1');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Dismiss', 'Remove queued message 1'],
        status: [
          'This message was not removed. It may still be sent. CMA could not be reached. Check your connection, then try again.',
        ],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: { box: 'absent', editable: false, send: 'absent' },
      presses: { 'Remove queued message 1': [] },
    },
    'a removal never arrived, and its repetition met too many requests': {
      arrange: async (stage) => {
        await removed(() => neverArrived)(stage);
        stage.service.state.changes.push(tooMany());
        await stage.press('Retry removal');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
          'Retry removal (disabled)',
        ],
        status: [
          "We couldn't confirm that this message was removed. It may still be sent. Too many requests in a short time. Try again after 16 Sept 2026, 00:00:42 UTC.",
        ],
      },
      sent: [...twoSent, 'remove message 2, key-3', 'remove message 2, key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
    },
    // "Retry edit" is what ends an edit whose message needs a look.
    'an edit never arrived, its message needs a review, and the edit is repeated': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        await parked(stage);
        await stage.press('Retry edit');
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: lateEdit,
      },
      sent: [
        ...twoSent,
        'change message 2 to "Second, edited", key-3',
        'change message 2 to "Second, edited", key-3',
      ],
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'an edit arrived but its answer was lost, its message needs a review, and the edit is repeated':
      {
        arrange: async (stage) => {
          await edited(() => answerLost)(stage);
          await parked(stage);
          await stage.press('Retry edit');
        },
        sees: {
          send: 'Stop response',
          messages: [
            'First',
            'Second, edited: Needs review: “Dismiss” hides it here and does not take it back.',
          ],
          actions: ['Refresh status', 'Copy message', 'Dismiss'],
        },
        sent: [
          ...twoSent,
          'change message 2 to "Second, edited", key-3',
          'change message 2 to "Second, edited", key-3',
        ],
        received: ['First (running)', 'Second, edited (parked)'],
        another: 'Queue message',
        presses: { 'Refresh status': [] },
      },
    // An open edit whose message leaves the list.
    'an edit never arrived and the run of its message is lost': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.lose(stage.service.admitted[1]!);
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Message status could not be confirmed. Refresh status.',
          'Edit awaiting confirmation',
          '[Second, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (lost)'],
      another: 'Queue message',
      reloaded: {
        box: 'absent',
        editable: false,
        send: 'absent',
        actions: ['Try again'],
        status: ['Agent unavailable'],
      },
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Refresh status': [],
      },
    },
    'an edit never arrived for a message of another tab, which expires': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'From another tab: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: [
          'Unconfirmed edit',
          '[From another tab, edited]',
          'We can’t tell whether this edit was applied. Compare it with the message.',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (running)', 'From another tab (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [] },
    },
    'an edit never arrived for a message of another tab, which is removed there': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        stage.service.removeElsewhere(stage.service.admitted[1]!);
        await stage.wait(60_000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        actions: ['Copy edit', 'Dismiss draft'],
        notes: [
          'Unconfirmed edit',
          '[From another tab, edited]',
          'We can’t tell whether this edit was applied.',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (running)', 'From another tab (cancelled)'],
      another: 'Queue message',
    },
    'an edit never arrived for a message of another tab, whose status cannot be read': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        stage.service.state.status = unavailable;
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['From another tab'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Message status could not be confirmed. Refresh status.',
          'Edit awaiting confirmation',
          '[From another tab, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (running)', 'From another tab (expired)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "From another tab, edited", key-1'],
        'Refresh status': [],
      },
    },
    'an edit never arrived for a message of another tab, and the list cannot be read': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        await unlisted(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['From another tab'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
        ],
        status: [editUnconfirmed],
        notes: [
          'Edit awaiting confirmation',
          '[From another tab, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (running)', 'From another tab (queued)'],
      another: 'Queue message',
      presses: {
        'Refresh queue': [],
        'Retry edit': ['change message 2 to "From another tab, edited", key-1'],
      },
    },
    'an edit never arrived for a message of another tab, which needs a review': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['From another tab'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Needs review',
          'Edit awaiting confirmation',
          '[From another tab, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (running)', 'From another tab (parked)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "From another tab, edited", key-1'],
        'Refresh status': [],
      },
    },
    'an edit never arrived for a message of another tab, which starts': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        await started(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'From another tab'],
        actions: ['Copy edit', 'Dismiss draft'],
        notes: [
          'Unapplied edit',
          '[From another tab, edited]',
          'The queued message changed before this edit could be applied. Copy your draft to use it again.',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (completed)', 'From another tab (running)'],
      another: 'Queue message',
    },
    'an edit never arrived for a message of another tab, which nobody knows any more': {
      open: otherTab,
      arrange: async (stage) => {
        await editedOther(stage);
        stage.service.state.status = () => Promise.resolve(refusal(404, 'response_not_found'));
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'From another tab: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
        ],
        actions: ['Copy message', 'Dismiss', 'Copy edit', 'Dismiss draft'],
        notes: [
          'Unconfirmed edit',
          '[From another tab, edited]',
          'We can’t tell whether this edit was applied. Compare it with the message.',
        ],
      },
      sent: ['change message 2 to "From another tab, edited", key-1'],
      received: ['First (running)', 'From another tab (expired)'],
      another: 'Queue message',
    },
    'an edit never arrived for a message of another tab, which nobody knows any more, and the list cannot be read':
      {
        open: otherTab,
        arrange: async (stage) => {
          await editedOther(stage);
          stage.service.state.status = () => Promise.resolve(refusal(404, 'response_not_found'));
          stage.service.state.list = unavailable;
          await expired(stage);
        },
        sees: {
          send: 'Stop response',
          messages: [
            'First',
            'From another tab: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
          ],
          actions: ['Copy message', 'Dismiss', 'Refresh queue', 'Copy edit', 'Dismiss draft'],
          notes: [
            'Unconfirmed edit',
            '[From another tab, edited]',
            'We can’t tell whether this edit was applied. Compare it with the message.',
          ],
        },
        sent: ['change message 2 to "From another tab, edited", key-1'],
        received: ['First (running)', 'From another tab (expired)'],
        another: 'Queue message',
        presses: { 'Refresh queue': [] },
      },
    // A message that waits although no list has said so.
    'a message waits and the list could not be read since it was sent': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = unavailable;
        await stage.send('Second');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
        ],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [] },
    },
    'a message waits and the server has no list': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = () => Promise.resolve(refusal(404, 'response_not_found'));
        await stage.send('Second');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Remove queued message 1 (disabled)'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
    },
    'a message waits and the list has no answer since it was sent': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = () => new Promise(() => {});
        await stage.send('Second');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Remove queued message 1 (disabled)'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
    },
    'two messages wait and the list could not be read since they were sent': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = unavailable;
        await stage.send('Second');
        await stage.settle(5000);
        await stage.send('Third');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second', 'Third'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
          'Edit queued message content (disabled)',
          'Remove queued message 2 (disabled)',
        ],
      },
      sent: [...twoSent, 'send "Third", key-3'],
      received: ['First (running)', 'Second (queued)', 'Third (queued)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [] },
    },
    'a message without a list starts': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = unavailable;
        await stage.send('Second');
        await stage.settle(5000);
        await started(stage);
      },
      sees: { send: 'Stop response', messages: ['First', 'Second'], actions: ['Refresh queue'] },
      sent: twoSent,
      received: ['First (completed)', 'Second (running)'],
      another: 'Queue message',
      presses: { 'Refresh queue': [] },
    },
    'a message without a list is the next one, and the reply before it has ended': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = unavailable;
        await stage.send('Second');
        await stage.settle(5000);
        await stage.finish(0);
        await stage.settle(5000);
      },
      sees: { messages: ['First', 'Second: Sent'], actions: ['Refresh queue'] },
      sent: twoSent,
      received: ['First (completed)', 'Second (queued)'],
      another: 'Send message',
      presses: { 'Refresh queue': [] },
    },
    'a message without a list and a status is the next one, and the reply before it has ended': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = unavailable;
        stage.service.state.status = unavailable;
        await stage.send('Second');
        await stage.settle(5000);
        await stage.finish(0);
        await stage.settle(5000);
      },
      sees: {
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Refresh queue',
          'Edit queued message content (disabled)',
          'Remove queued message 1 (disabled)',
        ],
      },
      sent: twoSent,
      received: ['First (completed)', 'Second (queued)'],
      another: 'Send message',
      presses: { 'Refresh queue': [] },
    },
    'a message without a list expires': {
      arrange: async (stage) => {
        await whileRunning(stage);
        stage.service.state.list = unavailable;
        await stage.send('Second');
        await stage.settle(5000);
        await expired(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First', 'Second: Expired before starting'],
        actions: ['Restore to draft', 'Copy message', 'Dismiss', 'Refresh queue'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (expired)'],
      another: 'Queue message',
      presses: { 'Restore to draft': [], 'Refresh queue': [] },
    },
    'the browser cannot save an edit': {
      arrange: async (stage) => {
        await withQueued(stage);
        saveNothing();
        await stage.editQueued(1, 'Second, edited');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Cancel', 'Save'],
        status: ['Nothing was sent, because this browser can’t save it.'],
        notes: ['Queued message (quiet)', '[Second, edited]'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Dismiss error', 'Edit queued message content', 'Remove queued message 1'],
        status: ['This browser couldn’t save what became of your message. Keep this page open.'],
      },
      presses: { Cancel: [], Save: [] },
    },
    'the browser cannot save a removal': {
      arrange: async (stage) => {
        await withQueued(stage);
        saveNothing();
        await stage.press('Remove queued message 1');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content', 'Remove queued message 1'],
        status: [
          'This message was not removed, because this browser can’t save it. It may still be sent.',
        ],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Dismiss error', 'Edit queued message content', 'Remove queued message 1'],
        status: ['This browser couldn’t save what became of your message. Keep this page open.'],
      },
      presses: { 'Remove queued message 1': [] },
    },
    'the browser cannot save that an edit is repeated': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        saveNothing();
        await stage.press('Retry edit');
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: ['Edit queued message content (disabled)', 'Copy edit', 'Retry edit'],
        status: ['Nothing was sent again, because this browser can’t save it.'],
        notes: openEdit,
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (queued)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Dismiss error',
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
        ],
        status: [
          'This browser couldn’t save what became of your message. Keep this page open.',
          editUnconfirmed,
        ],
        notes: openEdit,
      },
      presses: { 'Retry edit': [] },
    },
    'a message needs a review, and its status cannot be read when somebody asks': {
      arrange: async (stage) => {
        await withQueued(stage);
        await parked(stage);
        stage.service.state.status = unavailable;
        await stage.press('Refresh status');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: Its status could not be read just now. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'a message needs a review, and the account may not ask about it any more': {
      arrange: async (stage) => {
        await withQueued(stage);
        await parked(stage);
        stage.service.state.status = () => Promise.resolve(refusal(403, 'response_forbidden'));
        await stage.press('Refresh status');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: Its status could not be read just now. “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      reloaded: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      presses: { 'Refresh status': [] },
    },
    'a message needs a review, and the list cannot be read when somebody asks': {
      arrange: async (stage) => {
        await withQueued(stage);
        await parked(stage);
        stage.service.state.list = unavailable;
        await stage.press('Refresh status');
        await stage.settle(5000);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss', 'Refresh queue'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [], 'Refresh queue': [] },
    },
    // The status can say for good that somebody has to look, while the list of reviews says nothing.
    'a message needs a review that the list of reviews does not name': {
      arrange: async (stage) => {
        await withQueued(stage);
        stage.service.state.silentReviews = true;
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'Second: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      sent: twoSent,
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'an edit never arrived and the list of reviews does not name its message': {
      arrange: async (stage) => {
        await edited(() => neverArrived)(stage);
        stage.service.state.silentReviews = true;
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: ['First'],
        queue: ['Second'],
        actions: [
          'Edit queued message content (disabled)',
          'Copy edit',
          'Retry edit',
          'Refresh status',
        ],
        status: [editUnconfirmed],
        notes: [
          'Needs review',
          'Edit awaiting confirmation',
          '[Second, edited]',
          'The edit is saved in this browser. It has not been confirmed. (quiet)',
        ],
      },
      sent: [...twoSent, 'change message 2 to "Second, edited", key-3'],
      received: ['First (running)', 'Second (parked)'],
      another: 'Queue message',
      presses: {
        'Retry edit': ['change message 2 to "Second, edited", key-3'],
        'Refresh status': [],
      },
    },
    'an edit never arrived for a message of another tab, and the list of reviews does not name it':
      {
        open: otherTab,
        arrange: async (stage) => {
          await editedOther(stage);
          stage.service.state.silentReviews = true;
          await parked(stage);
        },
        sees: {
          send: 'Stop response',
          messages: ['First'],
          queue: ['From another tab'],
          actions: [
            'Edit queued message content (disabled)',
            'Copy edit',
            'Retry edit',
            'Refresh status',
          ],
          status: [editUnconfirmed],
          notes: [
            'Needs review',
            'Edit awaiting confirmation',
            '[From another tab, edited]',
            'The edit is saved in this browser. It has not been confirmed. (quiet)',
          ],
        },
        sent: ['change message 2 to "From another tab, edited", key-1'],
        received: ['First (running)', 'From another tab (parked)'],
        another: 'Queue message',
        presses: {
          'Retry edit': ['change message 2 to "From another tab, edited", key-1'],
          'Refresh status': [],
        },
      },
    'a message of another tab needs a review that the list of reviews does not name': {
      open: otherTab,
      arrange: async (stage) => {
        await stage.settle(2000);
        stage.service.state.silentReviews = true;
        await parked(stage);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'From another tab: Needs review: “Dismiss” hides it here and does not take it back.',
        ],
        actions: ['Refresh status', 'Copy message', 'Dismiss'],
      },
      received: ['First (running)', 'From another tab (parked)'],
      another: 'Queue message',
      presses: { 'Refresh status': [] },
    },
    'a message of another tab needed a review, and that is over': {
      open: otherTab,
      arrange: async (stage) => {
        await stage.settle(2000);
        await parked(stage);
        stage.service.lose(stage.service.admitted[1]!);
        await stage.wait(75_000);
      },
      sees: {
        send: 'Stop response',
        messages: [
          'First',
          'From another tab: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
        ],
        actions: ['Copy message', 'Dismiss'],
      },
      received: ['First (running)', 'From another tab (lost)'],
      another: 'Queue message',
      reloaded: {
        messages: [
          'First',
          'From another tab: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
        ],
        actions: ['Copy message', 'Dismiss'],
      },
    },
  },
} satisfies Record<string, Record<string, Situation>>;

/** Buttons that act on a message. Copying, dismissing and opening an editor send nothing. */
const acts = (label: string) =>
  label !== 'absent' && !/\(disabled\)$|^(Copy|Dismiss|Edit queued|Stop)/.test(label);
const counted = (labels: readonly string[]) =>
  labels.map((label, index) => {
    const equal = labels.filter((other) => other === label).length;
    const before = labels.slice(0, index).filter((other) => other === label).length;
    return equal > 1 ? `${label} (${String(before + 1)})` : label;
  });

/** Opens pages for the tests of a file, one after the other, and closes the last one. */
export function stages() {
  let opened: Stage | undefined;
  beforeEach(() => tabStorage().clear());
  afterEach(() => {
    opened?.close();
    opened = undefined;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });
  return async (options?: StageOptions) => (opened = await openStage(options));
}

/** The files that run the groups. */
export const rowFiles = Object.keys(import.meta.glob('./inputRows.*.ui.test.tsx'));

/** Runs one group. With a file for each, none of them takes long or needs much memory. */
export const describeRows = (group: keyof typeof inputRows) =>
  describe.each(Object.entries<Situation>(inputRows[group]))('%s', (_, situation) => {
    const openPage = stages();
    const { open, arrange, sees, sent = [], received = [], another, presses = {} } = situation;
    const { sends = [], ...afterReload } = situation.reloaded ?? { ...sees, sends: [] };

    async function reach() {
      const stage = await openPage(open);
      await arrange?.(stage);
      return stage;
    }

    it('shows and sends', async () => {
      const stage = await reach();
      const seen = stage.screen();
      expect(seen).toEqual({ ...idle, ...sees });
      expect(stage.sent()).toEqual(sent);
      expect(stage.service.received()).toEqual(received);
      expect(counted([seen.send, ...seen.actions].filter(acts))).toEqual(Object.keys(presses));
      if (!seen.editable) return expect(another).toBe('-');
      await stage.type('Something else');
      expect(stage.screen().send).toBe(another);
    });

    if (situation.cutsOff)
      it('loses nothing if the page is gone before it draws that', async () => {
        const stage = await openPage({ ...open, endsAtOnce: true });
        await arrange!(stage);
        // The draft was not saved any more, so the text and its files are at the message still.
        if (sees.box) {
          expect(stage.screen()).toMatchObject({ box: '', saved: '' });
          await stage.press('Restore to draft');
        }
        expect(stage.screen()).toEqual({ ...idle, ...sees });
        expect(stage.sent()).toEqual(sent);
        expect(stage.service.received()).toEqual(received);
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
        const [, equal, position] = /^(.*) \((\d)\)$/.exec(label) ?? [];
        await (equal ? stage.press(equal, Number(position)) : stage.press(label));
        expect(stage.sent(before)).toEqual(requests);
      });
  });
