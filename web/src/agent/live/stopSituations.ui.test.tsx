import { act, fireEvent, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import type { AuthState } from '../../auth/types';
import { currentTransportUser } from '../../auth/retryMetadata';
import { binding, item, json, page } from '../transport/controller.fixture';
import {
  openStage,
  refusal,
  server,
  stopScreen,
  type Stage,
  type StageOptions,
  type StopScreen,
} from './stopSituations.fixture';

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

interface Situation {
  readonly open?: StageOptions;
  readonly arrange?: (stage: Stage) => Promise<unknown>;
  readonly sees: StopScreen;
  /** Each enabled button and everything the page sends when it is pressed. */
  readonly presses?: Readonly<Record<string, readonly string[]>>;
}

const scope = 'Running Sandbox commands may continue.';
const canStop: StopScreen = {
  header: 'Working',
  button: 'Stop response',
  describedAs: `Esc to stop ${scope}`,
  actions: [],
  status: ['Working'],
};
const stopping: StopScreen = {
  header: 'Stopping',
  button: 'Stopping response (disabled)',
  describedAs: 'Stopping…',
  actions: [],
  status: ['Stopping…'],
};
const checking: StopScreen = {
  header: 'Working',
  button: 'Stop response (disabled)',
  describedAs: 'Checking Stop request…',
  actions: [],
  status: ['Working', 'Checking Stop request…'],
};
const unresolved: StopScreen = {
  header: 'Working',
  button: 'Stop response (disabled)',
  describedAs: 'The reply is still running.',
  actions: ['Try stopping again'],
  status: ['The reply is still running.'],
};
const waiting: StopScreen = {
  ...unresolved,
  actions: ['Try stopping again (disabled)'],
  status: [
    'The server is busy. You can try stopping again soon. (quiet)',
    'The reply is still running.',
  ],
};
const waitOver: StopScreen = {
  ...unresolved,
  status: ['You can try stopping again now.', 'The reply is still running.'],
};
const gone: StopScreen = { header: 'Ready', button: 'absent', actions: [], status: [] };
const accessNotice =
  'Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.';
const accessChecking: StopScreen = {
  header: 'Status unavailable',
  button: 'Stop response (disabled)',
  describedAs: 'Checking Agent access…',
  actions: [],
  status: ['Activity status is unconfirmed', accessNotice, 'Checking Agent access…'],
};
const returned: StopScreen = {
  ...canStop,
  button: 'Stop response (disabled)',
  describedAs: undefined,
};
const cannotStop = (reason: string): StopScreen => ({
  ...canStop,
  button: 'Stop response (disabled)',
  describedAs: reason,
  status: ['Working', reason],
});
const unreadable = 'We couldn’t check this action. Reload the conversation to try again.';
const accountUnavailable = new ApiError(503, 'Busy', 'unavailable', undefined, 1000);
const connectionLost = 'CMA could not be reached. Check your connection, then try again.';

const stop = ['read the response', 'stop, key-1, revision 10'];
const sendAgain = [
  'look up key-1',
  'read the response',
  'check permission',
  'stop, key-1, revision 10',
];
const firstReply = {
  firstMessage: {
    purpose: 'task',
    state: 'write_confirmed',
    queuedAt: '2026-09-16T00:00:00Z',
    turnSequence: 1,
  },
} as const;
const recovery = { enabled: true, delay: () => 1000 };

/** A Stop whose answer never arrived stays saved in this tab. */
async function saveUnanswered(stage: Stage) {
  server.loses(stage.h);
  await stage.press();
}

const situations: Record<string, Situation> = {
  'no response is running': {
    arrange: (stage) => stage.end('turn_completed'),
    sees: gone,
  },
  'a response is running': {
    sees: canStop,
    presses: { 'Stop response': [...stop, 'read the delivery'] },
  },
  'the response has no identity yet': {
    open: {
      before: (h) =>
        h.snapshot.mockImplementation(async () =>
          json(page([item(1, { type: 'turn_started', turn_sequence: 1 })], 1)),
        ),
    },
    sees: {
      ...canStop,
      button: 'Stop response (disabled)',
      describedAs: 'Stop is unavailable because this turn has no bound response.',
      status: ['Working', 'Stop is unavailable because this turn has no bound response.'],
    },
  },
  'the first reply is running': {
    open: { detail: firstReply },
    sees: canStop,
    presses: { 'Stop response': [...stop, 'read the delivery'] },
  },

  'pressed, the runtime cannot stop the response': {
    arrange: async (stage) => {
      server.observes(stage.h, {
        runtime_support: { cancel: false, steer: true, resolve_approval: true },
      });
      await stage.press();
    },
    sees: cannotStop('This Agent’s runtime does not support stopping this response.'),
  },
  'pressed, the server does not let this person read the response for a while': {
    arrange: async (stage) => {
      stage.h.observe.mockImplementationOnce(async () => refusal(403, 'forbidden'));
      await stage.press();
    },
    sees: { ...canStop, status: ['You do not have access to this Agent.', 'Working'] },
    presses: { 'Stop response': [...stop, 'read the delivery'] },
  },
  'pressed, the response is no longer active on the server': {
    arrange: async (stage) => {
      server.observes(stage.h, { target_active: false });
      await stage.press();
    },
    sees: cannotStop('This response is no longer active.'),
  },
  'pressed, the server has not answered': {
    arrange: async (stage) => {
      server.neverAnswers(stage.h);
      await stage.press();
    },
    sees: stopping,
  },
  accepted: {
    arrange: async (stage) => {
      server.stillDelivering(stage.h);
      await stage.press();
    },
    sees: stopping,
  },
  'accepted, not ended for less than 30 seconds': {
    arrange: async (stage) => {
      server.stillDelivering(stage.h);
      await stage.press();
      await stage.wait(29_999);
    },
    sees: stopping,
  },
  'accepted, not ended for 30 seconds': {
    arrange: async (stage) => {
      server.stillDelivering(stage.h);
      await stage.press();
      await stage.wait(30_000);
    },
    sees: {
      ...stopping,
      actions: ['Check status'],
      status: ['Interruption is not confirmed yet.'],
    },
    presses: { 'Check status': ['reload the conversation', 'read the delivery'] },
  },
  'accepted, the delivery failed': {
    arrange: async (stage) => {
      server.deliveryFailed(stage.h);
      await stage.press();
    },
    sees: {
      ...canStop,
      actions: ['Check status'],
      status: ['The Stop request could not be delivered.'],
    },
    presses: {
      'Stop response': ['read the response', 'stop, key-2, revision 10', 'read the delivery'],
      'Check status': ['reload the conversation', 'read the delivery'],
    },
  },
  'accepted, the delivery cannot be read': {
    arrange: async (stage) => {
      stage.h.command.mockImplementation(async () => refusal(404, 'not_found'));
      await stage.press();
    },
    sees: {
      ...stopping,
      actions: ['Check status'],
      status: [unreadable],
    },
    presses: { 'Check status': ['reload the conversation', 'read the delivery'] },
  },

  'the server is busy and says when to return': {
    arrange: async (stage) => {
      server.refuses(stage.h, 503, 'response_control_busy', 5);
      await stage.press();
      await stage.wait(4999);
    },
    sees: stopping,
  },
  'the server is still busy after that wait': {
    arrange: async (stage) => {
      server.refuses(stage.h, 503, 'response_control_busy', 5);
      await stage.press();
      await stage.wait(5000);
    },
    sees: waiting,
  },
  'the server is busy and names no time': {
    arrange: async (stage) => {
      server.refuses(stage.h, 503, 'response_control_busy');
      await stage.press();
      await stage.wait(1000);
    },
    sees: unresolved,
    presses: { 'Try stopping again': sendAgain },
  },
  'another command changed the response twice': {
    arrange: async (stage) => {
      server.refuses(stage.h, 409, 'response_control_conflict');
      await stage.press();
    },
    sees: unresolved,
    presses: { 'Try stopping again': [...sendAgain, ...sendAgain] },
  },
  'the server refused an outdated revision': {
    arrange: async (stage) => {
      server.refuses(stage.h, 409, 'response_control_not_admitted');
      await stage.press();
      server.observes(stage.h, { agent_revision: 12 });
      stage.h.control.mockClear();
    },
    sees: unresolved,
    presses: {
      'Try stopping again': ['read the response', 'check permission', 'stop, key-2, revision 12'],
    },
  },
  'the server found the request invalid': {
    arrange: async (stage) => {
      server.refuses(stage.h, 422, 'invalid_control_request');
      await stage.press();
    },
    sees: { ...canStop, status: ['The action didn’t go through. Please try again.', 'Working'] },
    presses: { 'Stop response': ['read the response', 'stop, key-2, revision 10'] },
  },
  'the connection was lost before the request': {
    arrange: async (stage) => {
      stage.h.observe.mockRejectedValueOnce(new TypeError('connection closed'));
      await stage.press();
    },
    sees: {
      ...canStop,
      status: [connectionLost, 'Working'],
    },
    presses: { 'Stop response': [...stop, 'read the delivery'] },
  },
  'the read before the request is refused and the server says when to return': {
    arrange: async (stage) => {
      stage.h.observe.mockImplementationOnce(async () => refusal(429, 'rate_limited', 5));
      await stage.press();
      expect(stopScreen()).toEqual(waiting);
      await stage.wait(5000);
    },
    sees: waitOver,
    presses: { 'Try stopping again': [...stop, 'read the delivery'] },
  },
  'the read before the request is refused for a moment': {
    arrange: async (stage) => {
      stage.h.observe.mockImplementationOnce(async () => refusal(503, 'unavailable'));
      await stage.press();
    },
    sees: {
      ...canStop,
      status: ['CMA had a problem on its side. Try again in a moment.', 'Working'],
    },
    presses: { 'Stop response': [...stop, 'read the delivery'] },
  },
  'the account check failed and the server says when to return': {
    arrange: async (stage) => {
      stage.h.currentUser.mockRejectedValue(accountUnavailable);
      await stage.press();
    },
    sees: waiting,
  },
  'the account check failed, the wait is over': {
    arrange: async (stage) => {
      stage.h.currentUser.mockRejectedValueOnce(accountUnavailable);
      await stage.press();
      await stage.wait(1000);
    },
    sees: waitOver,
    presses: { 'Try stopping again': [...stop, 'read the delivery'] },
  },
  'the connection was lost after the request': {
    arrange: saveUnanswered,
    sees: unresolved,
    presses: { 'Try stopping again': [...sendAgain, 'read the delivery'] },
  },
  '429 with Retry-After': {
    arrange: async (stage) => {
      server.refuses(stage.h, 429, 'rate_limited', 40);
      await stage.press();
    },
    sees: waiting,
  },
  '429 with Retry-After, the wait is over': {
    arrange: async (stage) => {
      server.refuses(stage.h, 429, 'rate_limited', 40);
      await stage.press();
      await stage.wait(40_000);
    },
    sees: waitOver,
    presses: { 'Try stopping again': sendAgain },
  },
  '429 without Retry-After': {
    arrange: async (stage) => {
      server.refuses(stage.h, 429, 'rate_limited');
      await stage.press();
    },
    sees: unresolved,
    presses: { 'Try stopping again': sendAgain },
  },
  'automatic attempts continue': {
    open: { recovery },
    arrange: async (stage) => {
      server.refuses(stage.h, 503, 'unavailable');
      await stage.press();
      await stage.wait(999);
    },
    sees: stopping,
  },
  'automatic attempts are used up': {
    open: { recovery },
    arrange: async (stage) => {
      server.refuses(stage.h, 503, 'unavailable');
      await stage.press();
      await stage.wait(1000);
    },
    sees: unresolved,
    presses: { 'Try stopping again': sendAgain },
  },
  'Try stopping again, the server has not answered': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      server.neverAnswers(stage.h);
      await stage.press('Try stopping again');
    },
    sees: checking,
  },
  'Try stopping again finds that the response is over': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      server.observes(stage.h, { target_active: false });
      await stage.press('Try stopping again');
    },
    sees: cannotStop('This response is no longer active.'),
  },

  'reopened with a saved Stop, the lookup is running': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      server.neverLooksUp(stage.h);
      await stage.reopen();
    },
    sees: checking,
  },
  'reopened with a saved Stop, the server admitted it': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      server.admitted(stage.h);
      server.stillDelivering(stage.h);
      await stage.reopen();
    },
    sees: stopping,
  },
  'reopened with a saved Stop, the server does not know it': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      await stage.reopen();
    },
    sees: unresolved,
    presses: { 'Try stopping again': [...sendAgain, 'read the delivery'] },
  },
  'reopened with a saved Stop, the server has no lookup': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      server.lookupOff(stage.h);
      await stage.reopen();
    },
    sees: unresolved,
    presses: { 'Try stopping again': [...sendAgain, 'read the delivery'] },
  },
  'reopened with a saved Stop, the lookup failed': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      server.lookupFails(stage.h);
      await stage.reopen();
    },
    sees: unresolved,
    presses: { 'Try stopping again': ['look up key-1'] },
  },
  'reopened while the server asked to wait': {
    arrange: async (stage) => {
      server.refuses(stage.h, 429, 'rate_limited', 40);
      await stage.press();
      await stage.reopen();
    },
    sees: waiting,
  },
  'reopened after the response ended': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      stage.h.snapshot.mockImplementation(async () =>
        json(
          page(
            [
              item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
              item(2, { type: 'turn_cancelled', turn_sequence: 1 }),
            ],
            2,
          ),
        ),
      );
      await stage.reopen();
    },
    sees: gone,
  },

  'the response ended before the answer': {
    arrange: async (stage) => {
      server.neverAnswers(stage.h);
      await stage.press();
      await stage.end();
    },
    sees: gone,
  },
  'the next response started before the answer': {
    arrange: async (stage) => {
      server.neverAnswers(stage.h);
      await stage.press();
      await stage.end();
      await stage.startNext();
    },
    sees: canStop,
  },
  'the next response started with a saved Stop for the last one': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      await stage.end();
      await stage.startNext();
    },
    sees: canStop,
  },

  'access is being checked': {
    arrange: (stage) => stage.setAccess('checking'),
    sees: accessChecking,
  },
  'access is being checked after an accepted Stop': {
    arrange: async (stage) => {
      server.stillDelivering(stage.h);
      await stage.press();
      await stage.setAccess('checking');
    },
    sees: accessChecking,
  },
  'access is being checked with a saved Stop': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      await stage.setAccess('checking');
    },
    sees: accessChecking,
  },
  'the person returned to the tab': {
    arrange: (stage) => stage.setAccess('rechecking'),
    sees: returned,
  },
  'the person returned to the tab after an accepted Stop': {
    arrange: async (stage) => {
      server.stillDelivering(stage.h);
      await stage.press();
      await stage.setAccess('rechecking');
    },
    sees: stopping,
  },
  'the person returned to the tab with a saved Stop': {
    arrange: async (stage) => {
      await saveUnanswered(stage);
      await stage.setAccess('rechecking');
    },
    sees: { ...unresolved, actions: ['Try stopping again (disabled)'] },
  },
  'access is back after it interrupted the request': {
    arrange: async (stage) => {
      server.neverAnswers(stage.h);
      await stage.press();
      await stage.setAccess('checking');
      await stage.setAccess('granted');
      await stage.wait(1000);
    },
    sees: unresolved,
    presses: { 'Try stopping again': [...sendAgain, 'read the delivery'] },
  },
  'access is back, and the server has the request that this interrupted': {
    arrange: async (stage) => {
      server.neverAnswers(stage.h);
      await stage.press();
      await stage.setAccess('checking');
      server.admitted(stage.h);
      await stage.setAccess('granted');
      await stage.wait(1000);
    },
    sees: stopping,
  },
  'access is lost: another account signed in': {
    arrange: async (stage) => {
      stage.h.currentUser.mockResolvedValue('someone-else');
      await stage.press();
    },
    sees: {
      ...gone,
      header: '',
      status: ['Agent unavailableYour sign-in changed. Open the Agent again to continue.'],
    },
  },
  'access is lost: the server refuses the person': {
    arrange: async (stage) => {
      server.refuses(stage.h, 403, 'forbidden');
      await stage.press();
    },
    sees: {
      ...unresolved,
      status: ['You do not have access to this Agent.', 'The reply is still running.'],
    },
    presses: { 'Try stopping again': sendAgain },
  },
  'a reader who does not own the Agent': {
    arrange: async (stage) => {
      await stage.setAccess('other-owner');
      await stage.reopen();
    },
    sees: {
      ...canStop,
      button: 'Stop response (disabled)',
      describedAs: 'Only the owner can stop this response.',
      status: [
        'Activity status is unconfirmed',
        'Only the owner can send messages to this agent.',
        'Only the owner can stop this response.',
      ],
    },
  },

  'a message interrupts the response': {
    arrange: async (stage) => {
      server.stillDelivering(stage.h);
      await stage.chooseInterrupt('Do this first');
      await stage.press('Interrupt with message');
    },
    sees: stopping,
  },
  'a message could not interrupt the response': {
    arrange: async (stage) => {
      server.deliveryFailed(stage.h);
      await stage.chooseInterrupt('Do this first');
      await stage.press('Interrupt with message');
    },
    sees: {
      ...canStop,
      status: ['The current task could not be stopped. Your new message is saved.', 'Working'],
    },
    presses: {
      'Stop response': ['read the response', 'stop, key-2, revision 10', 'read the delivery'],
    },
  },
  'a message interrupts the response after a Stop was not delivered': {
    arrange: async (stage) => {
      server.deliveryFailed(stage.h);
      await stage.press();
      server.stillDelivering(stage.h);
      await stage.chooseInterrupt('Do this first');
      await stage.press('Interrupt with message');
    },
    sees: stopping,
  },
  'a Stop is accepted after a message was not delivered': {
    arrange: async (stage) => {
      server.deliveryFailed(stage.h);
      await stage.chooseInterrupt('Do this first');
      await stage.press('Interrupt with message');
      server.stillDelivering(stage.h);
      await stage.press();
    },
    sees: stopping,
  },
  'neither a message nor the Stop after it was delivered': {
    arrange: async (stage) => {
      server.deliveryFailed(stage.h);
      await stage.chooseInterrupt('Do this first');
      await stage.press('Interrupt with message');
      await stage.press();
    },
    sees: {
      ...canStop,
      actions: ['Check status'],
      status: ['The Stop request could not be delivered.'],
    },
  },
  'a message that interrupts the response was not answered': {
    arrange: async (stage) => {
      stage.h.interrupt.mockRejectedValueOnce(new TypeError('connection closed'));
      await stage.chooseInterrupt('Do this first');
      await stage.press('Interrupt with message');
    },
    sees: {
      ...unresolved,
      // The unsent text is still in the composer, so its button sends.
      button: 'absent',
      describedAs: undefined,
      actions: [],
      status: [
        'We couldn’t confirm your new message. Your draft is saved.Try again',
        'The reply is still running.',
      ],
    },
  },

  'older protocol: a response is running': {
    open: { protocol: 'v1' },
    sees: canStop,
    presses: { 'Stop response': ['stop (older protocol), key-1', 'reload the conversation'] },
  },
  'older protocol: pressed, the server has not answered': {
    open: { protocol: 'v1' },
    arrange: async (stage) => {
      stage.interruptAgent.mockReturnValue(new Promise(() => {}));
      await stage.press();
    },
    sees: stopping,
  },
  'older protocol: accepted, the response still runs': {
    open: { protocol: 'v1' },
    arrange: (stage) => stage.press(),
    sees: stopping,
  },
  'older protocol: accepted, not ended for 30 seconds': {
    open: { protocol: 'v1' },
    arrange: async (stage) => {
      await stage.press();
      await stage.settle(30_000);
    },
    sees: {
      ...canStop,
      actions: ['Check status'],
      status: ['Interruption is not confirmed yet.'],
    },
    presses: {
      'Stop response': ['stop (older protocol), key-2', 'reload the conversation'],
      'Check status': ['reload the conversation'],
    },
  },
  'older protocol: the server is busy': {
    open: { protocol: 'v1' },
    arrange: async (stage) => {
      stage.interruptAgent.mockRejectedValue(
        new ApiError(429, 'Busy', 'rate_limited', undefined, 10_000),
      );
      await stage.press();
    },
    sees: waiting,
  },
  'older protocol: the server is busy, the wait is over': {
    open: { protocol: 'v1' },
    arrange: async (stage) => {
      stage.interruptAgent.mockRejectedValue(
        new ApiError(429, 'Busy', 'rate_limited', undefined, 10_000),
      );
      await stage.press();
      await stage.settle(10_000);
    },
    sees: waitOver,
    presses: { 'Try stopping again': ['stop (older protocol), key-1'] },
  },
};

describe('what a person sees of Stop and what a press sends', () => {
  it.each(Object.entries(situations))('%s', async (_name, { open, arrange, sees, presses }) => {
    const labels = Object.keys(presses ?? {});
    // Each press starts from its own fresh copy of the situation.
    for (const label of labels.length > 0 ? labels : [undefined]) {
      sessionStorage.clear();
      const stage = await openStage(open);
      await arrange?.(stage);
      expect(stopScreen()).toEqual(sees);
      const enabled = [sees.button, ...sees.actions].filter(
        (name) => name !== 'absent' && !name.endsWith('(disabled)'),
      );
      if (presses) expect(enabled.sort()).toEqual([...labels].sort());
      if (label !== undefined) {
        const before = stage.requests.length;
        await stage.press(label);
        expect(stage.sent(before)).toEqual(presses![label]);
      }
      stage.close();
      vi.useRealTimers();
      vi.restoreAllMocks();
    }
  });
});

it.each(['Escape', 'button'] as const)(
  'sends one Stop for %s and a second press in the same moment',
  async (first) => {
    const stage = await openStage();
    server.neverAnswers(stage.h);
    const field = screen.getByRole('textbox', { name: 'Message' });
    const button = screen.getByRole('button', { name: 'Stop response' });
    const escape = () => fireEvent.keyDown(field, { key: 'Escape' });
    const before = stage.requests.length;
    await act(async () => {
      if (first === 'Escape') escape();
      else fireEvent.click(button);
      escape();
      fireEvent.click(button);
    });
    await stage.settle();
    expect(stage.sent(before)).toEqual(stop);
    expect(stopScreen()).toEqual(stopping);
    stage.close();
  },
);

it('keeps the Stop on the page while "Check status" waits for a busy server, and after it', async () => {
  const stage = await openStage();
  server.stillDelivering(stage.h);
  await stage.press();
  await stage.wait(30_000);
  const overdue = stopScreen();
  expect(overdue).toMatchObject({ header: 'Stopping', actions: ['Check status'] });
  stage.readAgent.mockRejectedValueOnce(
    new ApiError(429, 'Busy', 'rate_limited', undefined, 10_000),
  );
  const before = stage.requests.length;
  // A conversation stays on the page while it is read again, and its Stop with it. The read goes
  // on by itself, so a person has nothing to press and nothing to wait for.
  const waiting = {
    header: 'Stopping',
    button: 'Stopping response (disabled)',
    actions: ['Checking… (disabled)'],
  };
  await stage.press('Check status');
  expect(stopScreen()).toMatchObject(waiting);
  expect(stage.sent(before)).toEqual(['reload the conversation']);
  await stage.settle(9999);
  // Nothing repeats the refused read before the time that the server named. The delivery of the Stop is another read and is asked about as often as before.
  const once = ['reload the conversation', 'read the delivery'];
  expect(stage.sent(before)).toEqual(once);
  expect(stopScreen()).toMatchObject(waiting);
  await stage.settle(1);
  expect(stage.sent(before)).toEqual([...once, ...once]);
  expect(stopScreen()).toEqual(overdue);
  expect(stage.h.control).toHaveBeenCalledOnce();
  stage.close();
});

const streamsOf = (stage: Stage) =>
  stage.requests.map(({ request }) => request).filter((request) => request.includes('/events?'));

it('reads on from its place when the server says that the response is over', async () => {
  const stage = await openStage();
  server.observes(stage.h, { target_active: false });
  const first = streamsOf(stage);
  expect(first).toHaveLength(1);
  await stage.press();
  // The open stream has not brought the end. The new one asks for the same place again.
  expect(streamsOf(stage)).toEqual([...first, ...first]);
  expect(stage.h.cancel).toHaveBeenCalledOnce();
  const over = cannotStop('This response is no longer active.');
  expect(stopScreen()).toEqual(over);
  // It has not brought the end either. Nothing else is tried without another press.
  await stage.wait(60_000);
  expect(streamsOf(stage)).toHaveLength(2);
  expect(stopScreen()).toEqual(over);
  await stage.end('turn_completed');
  expect(stopScreen()).toEqual(gone);
  stage.close();
});

it('reads on without a wait if the stream has closed just before that answer', async () => {
  const stage = await openStage();
  server.observes(stage.h, { target_active: false });
  await act(async () => stage.h.end());
  expect(streamsOf(stage)).toHaveLength(1);
  // No time passes during the press. By itself the next stream would come after 250 ms.
  await stage.press();
  expect(streamsOf(stage)).toHaveLength(2);
  expect(stopScreen()).toEqual(cannotStop('This response is no longer active.'));
  stage.close();
});

it('offers Stop for the next response after the server refused it for this one', async () => {
  const stage = await openStage();
  server.observes(stage.h, { target_active: false });
  await stage.press();
  expect(stopScreen()).toMatchObject({ describedAs: 'This response is no longer active.' });
  await stage.end('turn_completed');
  await stage.startNext();
  expect(stopScreen()).toEqual(canStop);
  expect(stage.h.control).not.toHaveBeenCalled();
  stage.close();
});

it('can stop the next response after one failed with an unanswered Stop', async () => {
  const stage = await openStage();
  await saveUnanswered(stage);
  await stage.end('turn_failed');
  await stage.startNext();
  expect(stopScreen()).toMatchObject({ button: 'Stop response', actions: [] });
  await stage.press();
  expect(stopScreen()).toMatchObject({ button: 'Stopping response (disabled)', actions: [] });
  const keys = stage.h.control.mock.calls.map(([response, init]) => [
    response,
    new Headers(init?.headers).get('Idempotency-Key'),
  ]);
  expect(keys).toEqual([
    ['resp_1', expect.any(String)],
    ['resp_2', expect.any(String)],
  ]);
  expect(keys[0]![1]).not.toBe(keys[1]![1]);
  stage.close();
});

it('older protocol: repeats a lost Stop under its key and never for the next response', async () => {
  const stage = await openStage({ protocol: 'v1' });
  stage.interruptAgent.mockRejectedValue(new TypeError('connection closed'));
  await stage.press();
  await stage.press();
  const event = { threadId: 'agt_1', timestamp: '2026-09-16T00:00:01Z' };
  await stage.legacyEvent({
    ...event,
    type: 'RUN_FINISHED',
    runId: '1',
    cursor: 2,
    outcome: { type: 'complete' },
  });
  await stage.legacyEvent({ ...event, type: 'RUN_STARTED', runId: '3', cursor: 3 });
  await stage.press();
  expect(stage.sent().filter((request) => request.startsWith('stop'))).toEqual([
    'stop (older protocol), key-1',
    'stop (older protocol), key-1',
    'stop (older protocol), key-2',
  ]);
  stage.close();
});

it('lets a person press again as soon as the server allows another account check', async () => {
  const user = { id: 'alice', handle: 'Alice', visitor: false, capabilities: [] } as const;
  let unavailable = false;
  const current = vi.fn(async (): Promise<AuthState> =>
    unavailable
      ? {
          status: 'error',
          reason: 'identity_unavailable',
          message: 'Unavailable',
          retry: { kind: 'http', status: 503, retryAfterMs: 1000 },
        }
      : { status: 'authenticated', user },
  );
  const stage = await openStage({
    before: (h) => h.currentUser.mockImplementation(currentTransportUser({ current })),
  });
  unavailable = true;
  await stage.press();
  expect(stopScreen()).toEqual(waiting);
  unavailable = false;
  await stage.wait(999);
  expect(stopScreen()).toEqual(waiting);
  await stage.wait(1);
  expect(stopScreen()).toEqual(waitOver);
  const before = stage.requests.length;
  await stage.press('Try stopping again');
  expect(stage.sent(before)).toEqual([...stop, 'read the delivery']);
  stage.close();
});
