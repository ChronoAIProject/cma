import { act, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { IdentityChangedError } from '../agent';
import { refusal, STARTED_AT, VIEWER, type Answer } from '../agent/live/inputService.fixture';
import { openStage, type Stage } from '../agent/live/inputSituations.fixture';
import { deferred } from '../data/testing/deferred.test-support';
import { openSharedAgentMessages } from './openSharedAgentMessages';

vi.mock('./openSharedAgentMessages', { spy: true });

let stage: Stage;
beforeEach(() => sessionStorage.clear());
afterEach(() => {
  stage.close();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const answerLost: Answer = { admitted: true, heard: 'connection lost' };
const neverArrived: Answer = { admitted: false, heard: 'connection lost' };

/** The message arrived. Neither its answer nor the first question about it reaches the page. */
async function unconfirmed() {
  stage = await openStage({ shared: true });
  const { service } = stage;
  service.answers.push(answerLost);
  service.state.lookups.push(() => Promise.resolve(refusal(503, 'response_unavailable')));
  await stage.send('Hello');
  expect(stage.screen().actions).toContain('Try again');
}

/** The person has signed in with another browser meanwhile, so the server finds no key. */
async function tryAgain() {
  stage.service.signInAgain();
  const before = stage.service.requests.length;
  await stage.press('Try again');
  expect(stage.sent(before)).toEqual(['look up key-1']);
  expect(stage.service.received()).toEqual(['Hello (completed)']);
  expect(stage.screen().messages.at(-1)).toMatch(/^Hello: Not confirmed/);
}

it('sends nothing again if the conversation that it has just read has the message', async () => {
  await unconfirmed();
  const { service } = stage;
  // It runs, and the live updates of the page do not say so.
  service.state.shared = false;
  service.start(service.admitted[0]!);
  service.finish(service.admitted[0]!);
  service.state.shared = true;
  await tryAgain();
});

it('sends nothing again if the live updates have shown the message', async () => {
  await unconfirmed();
  // The message is on the page now, so the page asks by itself, also when more comes, and nobody
  // answers.
  const nobody = () => Promise.resolve(refusal(503, 'response_unavailable'));
  stage.service.state.lookups.push(nobody, nobody);
  await stage.start(0);
  await stage.finish(0);
  await tryAgain();
});

it('says why the conversation does not show a message that ran, until it can be read', async () => {
  stage = await openStage({ shared: true });
  const { service } = stage;
  await stage.send('Hello');
  service.state.shared = false;
  service.start(service.admitted[0]!);
  service.finish(service.admitted[0]!);
  service.state.shared = true;
  service.state.unreadable = true;
  await stage.reload();
  await stage.wait(180_000);
  expect(stage.screen().messages).toEqual(['Hello: Sent']);
  expect(screen.getByRole('alert')).toHaveTextContent('Conversation history could not be loaded.');
  service.state.unreadable = false;
  await stage.press('Retry conversation activity');
  expect(stage.screen().messages).toEqual(['Hello']);
});

it('says that a message expired, also if the server writes that late', async () => {
  stage = await openStage({
    shared: true,
    before: ({ state }) => {
      state.queueDeadline = new Date(STARTED_AT + 60_000).toISOString();
    },
  });
  await stage.send('Hello');
  await stage.wait(70_000);
  expect(stage.screen().messages).toEqual(['Hello: Sent']);
  stage.service.expire(stage.service.admitted[0]!);
  await stage.wait(120_000);
  expect(stage.screen().messages).toEqual(['Hello: Expired before starting']);
});

it('asks nothing about a message while the tab is hidden, and once when it is back', async () => {
  stage = await openStage({ shared: true });
  await stage.send('Hello');
  const { requests } = stage.service;
  const questions = () => requests.filter(({ request }) => request.includes('/commands/')).length;
  const showTab = async (state: DocumentVisibilityState) => {
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state);
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    });
    await stage.settle();
  };
  await showTab('hidden');
  const before = questions();
  await stage.start(0);
  await stage.finish(0);
  await stage.wait(120_000);
  expect(questions()).toBe(before);
  await showTab('visible');
  expect(questions()).toBe(before + 1);
  expect(stage.screen().messages).toEqual(['Hello']);
});

it('says from when on the status of a message can be asked for again', async () => {
  stage = await openStage({ shared: true });
  const { state } = stage.service;
  state.status = async () => refusal(429, 'rate_limited', 30);
  await stage.send('Hello');
  const button = () => screen.getByRole('button', { name: 'Refresh status' });
  const line = () => screen.getByRole('region', { name: 'Message status' }).textContent;
  expect(button()).toBeDisabled();
  expect(line()).toMatch(/Try again after .* UTC\./);
  state.status = async () => refusal(503, 'response_unavailable');
  await stage.wait(30_000);
  expect(button()).toBeEnabled();
  expect(line()).not.toContain('Try again after');
});

const records = () => Object.keys({ ...sessionStorage }).filter((key) => /:messages:/.test(key));

it('forgets the messages of an account when another one has signed in', async () => {
  stage = await openStage({ shared: true });
  stage.service.answers.push(neverArrived);
  await stage.send('Hello');
  expect(records()).toHaveLength(1);
  stage.service.state.viewer = 'bob';
  await stage.press('Try again');
  expect(stage.screen().messages).toEqual([]);
  expect(records()).toEqual([]);
  // The same person can be back, but the tab knows nothing about the message any more.
  stage.service.state.viewer = VIEWER;
  await stage.reload();
  expect(stage.screen().messages).toEqual([]);
});

it('forgets them also when the sign-in has ended, without a press', async () => {
  stage = await openStage({ shared: true });
  await stage.send('Hello');
  expect(stage.screen().messages).toEqual(['Hello: Sent']);
  expect(records()).toHaveLength(1);
  stage.service.state.viewer = undefined;
  // The page asks by itself what became of the message.
  await stage.wait(30_000);
  expect(stage.screen().messages).toEqual([]);
  expect(records()).toEqual([]);
  stage.service.state.viewer = VIEWER;
  await stage.reload();
  expect(stage.screen().messages).toEqual([]);
});

it('shows the whole box to whoever writes, and moves nothing for its buttons', async () => {
  stage = await openStage({ shared: true });
  const box = screen.getByRole('textbox', { name: 'Message' });
  const area = box.closest('.agent-surface__input')!;
  area.scrollTop = 40;
  screen.getByRole('button', { name: /^Context usage/ }).focus();
  expect(area.scrollTop).toBe(40);
  box.focus();
  expect(area.scrollTop).toBe(0);
});

it('keeps the focus at the message, in the box with its text, or in the conversation', async () => {
  stage = await openStage({ shared: true });
  const focused = () => document.activeElement;
  const press = async (name: string) => {
    screen.getByRole('button', { name }).focus();
    await stage.press(name);
  };
  stage.service.answers.push(neverArrived, neverArrived);
  await stage.send('Hello');
  await press('Try again');
  expect(stage.screen().actions).toContain('Try again');
  expect(focused()).toHaveTextContent(/^Hello/);
  expect(focused()).toHaveAttribute('data-message-key');

  await press('Dismiss');
  expect(stage.screen().messages).toEqual([]);
  expect(focused()).toBe(screen.getByRole('group', { name: 'Conversation' }));

  stage.service.answers.push({ admitted: false, heard: refusal(422, 'invalid_response_input') });
  await stage.send('Second');
  await stage.reload();
  await press('Restore to draft');
  expect(stage.screen().box).toBe('Second');
  expect(focused()).toBe(screen.getByRole('textbox', { name: 'Message' }));
});

it.each([
  [409, 'agent_command_admission_conflict'],
  [404, 'response_not_found'],
])('does not speak of a message when Stop fails with %i %s', async (status, code) => {
  stage = await openStage();
  await stage.send('First');
  await stage.start(0);
  const answer: Answer = { admitted: false, heard: refusal(status, code) };
  stage.service.state.stops.push(answer, answer, answer);
  await stage.stop();
  await stage.settle(5000);
  expect(stage.sent().join()).toContain('stop response');
  expect(stage.screen().status.join()).not.toMatch(/your message|this message|reach this Agent/);
});

describe('a press before the messages of the page are open', () => {
  const CHANGED =
    'Your message wasn’t sent, because you changed it. Send it again when it is ready.';
  const WAITS = 'Send message (disabled)';

  /** "Hello" is pressed. Gives what ends the opening, or lets it fail. */
  async function pressedTooEarly() {
    const held = deferred<void>();
    vi.mocked(openSharedAgentMessages).mockImplementationOnce(async (...page) => {
      await held.promise;
      // Only this first call is held.
      return openSharedAgentMessages(...page);
    });
    stage = await openStage({ shared: true });
    await stage.send('Hello');
    return async (failure?: Error) => {
      await act(async () => (failure ? held.reject(failure) : held.resolve()));
      await stage.settle();
    };
  }

  it('waits in the box and goes out once', async () => {
    const open = await pressedTooEarly();
    expect(stage.screen()).toMatchObject({ box: 'Hello', send: WAITS, messages: [], status: [] });
    await open();
    expect(stage.sent()).toEqual(['send "Hello", key-1']);
    expect(stage.screen()).toMatchObject({ box: '', messages: ['Hello: Sent'], status: [] });
  });

  it.each([
    ['changed', 'Hello there'],
    ['cleared', ''],
  ])('ends and says so if the text is %s, and nothing goes out later', async (_, text) => {
    const open = await pressedTooEarly();
    await stage.type(text);
    const changed = stage.screen();
    await open();
    expect(stage.sent()).toEqual([]);
    expect(changed).toMatchObject({ box: text, status: [CHANGED] });
    expect(stage.screen()).toMatchObject({ box: text, messages: [], status: [CHANGED] });
  });

  it('sends only the new text, and once, if that is pressed before they are open', async () => {
    const open = await pressedTooEarly();
    await stage.type('Hello there');
    await stage.submit();
    const pressed = stage.screen();
    await open();
    expect(stage.sent()).toEqual(['send "Hello there", key-1']);
    expect(pressed).toMatchObject({ box: 'Hello there', send: WAITS });
    expect(stage.screen()).toMatchObject({ box: '', messages: ['Hello there: Sent'], status: [] });
  });

  it('keeps the text and says why if they cannot be opened, and the next press opens them', async () => {
    const open = await pressedTooEarly();
    await open(new TypeError('Failed to fetch'));
    expect(stage.sent()).toEqual([]);
    expect(stage.screen()).toMatchObject({
      box: 'Hello',
      send: 'Send message',
      status: ['Your message wasn’t sent. Please try again.'],
    });
    await stage.submit();
    expect(stage.sent()).toEqual(['send "Hello", key-1']);
    expect(stage.screen()).toMatchObject({ box: '', messages: ['Hello: Sent'] });
  });

  it('says only that another account has signed in, although the page empties the box', async () => {
    const open = await pressedTooEarly();
    await open(new IdentityChangedError());
    expect(stage.sent()).toEqual([]);
    expect(stage.screen()).toMatchObject({
      box: '',
      status: ['Your sign-in changed. Open the Agent again to continue.'],
    });
  });
});
