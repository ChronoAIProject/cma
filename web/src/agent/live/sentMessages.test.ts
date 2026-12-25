import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, type V2CommandStatus } from '@cma/client';
import { deferred } from '../../data/testing/deferred.test-support';
import type { ConversationMessage } from '../model';
import { noInput, savedInput, type InputMessage } from './input';
import type { StatusServer } from './inputDelivery';
import { InputStore } from './InputStore';
import { SentMessages } from './sentMessages';

const NOW = Date.UTC(2026, 8, 1);
beforeEach(() => void vi.useFakeTimers({ now: NOW }));
afterEach(() => void vi.useRealTimers());
const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

const accepted: InputMessage = {
  id: 'key-1',
  text: 'Hello',
  request: { kind: 'message' },
  from: { signIn: 'sign-in-1', after: 10 },
  delivery: { phase: 'accepted', commandId: 'cmd-1' },
};
const row = (sequence: number, content: string, runId?: string): ConversationMessage => ({
  id: `event-${String(sequence)}`,
  role: 'user',
  status: 'complete',
  sequence,
  content,
  runId,
});
const command = (given: Partial<V2CommandStatus>) =>
  ({
    status: 'queued',
    failure: null,
    delivery: null,
    review_required: false,
    turn_sequence: null,
    queue_deadline: new Date(NOW).toISOString(),
    receipt: { command_id: 'cmd-1' },
    ...given,
  }) as V2CommandStatus;

function open(messages = [accepted], awaitsList = false, withQuestions = true) {
  const store = new InputStore(
    { read: () => savedInput({ ...noInput, messages }), write: () => {} },
    () => 'sign-in-1',
    () => false,
  );
  let answer = async () => command({});
  /** The seconds at which the status was asked for. */
  const asked: number[] = [];
  const fails: { check?: Error; status?: Error; readable?: Error } = {};
  const questions: StatusServer = {
    check: async () => {
      if (fails.check) throw fails.check;
    },
    status: async (commandId) => {
      asked.push((Date.now() - NOW) / 1000);
      if (fails.status) throw fails.status;
      const known = await answer();
      return { ...known, receipt: { ...known.receipt, command_id: commandId } };
    },
    readable: async () => {
      if (fails.readable) throw fails.readable;
      return true;
    },
  };
  const lookUp = vi.fn<(id: string) => Promise<boolean>>().mockResolvedValue(true);
  const hold = vi.fn();
  const list = awaitsList ? { hold } : undefined;
  const sent = new SentMessages(store, withQuestions ? questions : undefined, lookUp, list);
  sent.permit(true);
  return {
    sent,
    asked,
    questions,
    lookUp,
    hold,
    state: store.state,
    report: store.report,
    says: (given: Partial<V2CommandStatus>) => void (answer = async () => command(given)),
    fails,
    messages: () => store.state().messages,
    conversation: () => store.state().conversation.map(({ text }) => text),
  };
}

describe('the messages of the conversation', () => {
  it('are not taken back by a reading that is behind', () => {
    const page = open();
    page.sent.showConversation({ messages: [row(11, 'One')], cursor: 11 });
    page.sent.showConversation({ messages: [row(11, 'One'), row(14, 'Two')], cursor: 20 });
    page.sent.showConversation({ messages: [row(11, 'One')], cursor: 12, activeRunId: '11' });
    expect(page.conversation()).toEqual(['One', 'Two']);
    expect(page.sent.cursor).toBe(20);
  });

  it('are complete when a later reading starts later, and in their order', () => {
    const page = open();
    page.sent.showConversation({ messages: [row(14, 'Two')], cursor: 20 });
    page.sent.showConversation({ messages: [row(11, 'One')], cursor: 12 });
    expect(page.conversation()).toEqual(['One', 'Two']);
  });

  it('belong to the command whose turn they started', async () => {
    const page = open();
    page.says({ status: 'completed', turn_sequence: 12 });
    page.sent.showConversation({
      messages: [row(11, 'Hello', '10'), row(13, 'Hello', '12')],
      cursor: 13,
    });
    await settle();
    expect(page.messages()).toEqual([]);
  });

  it('take the place of a message that ran, so it does not leave before', async () => {
    const page = open();
    page.says({ status: 'completed', turn_sequence: 12, observed_cursor: 15 });
    page.sent.showConversation({ messages: [row(11, 'One')], cursor: 11 });
    await settle();
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'accepted' } }]);
    // Its turn is there, but not yet all that the server has seen of it.
    page.sent.showConversation({
      messages: [row(11, 'One'), row(13, 'Hello', '12')],
      cursor: 13,
      activeRunId: '12',
    });
    await settle();
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'accepted', started: true } }]);
    page.sent.showConversation({ messages: [], cursor: 16 });
    await settle();
    expect(page.messages()).toEqual([]);
  });

  it('can be a message that has no answer yet', async () => {
    const page = open([{ ...accepted, delivery: { phase: 'unconfirmed' } }]);
    page.sent.showConversation({ messages: [row(9, 'Something else')], cursor: 9 });
    await settle();
    expect(page.lookUp).not.toHaveBeenCalled();
    page.sent.showConversation({ messages: [row(9, 'x'), row(11, 'Hello')], cursor: 11 });
    await settle();
    expect(page.lookUp.mock.calls).toEqual([['key-1']]);
  });
});

describe('the status of a message', () => {
  it('is asked for again after its time to wait, with growing pauses, until it is final', async () => {
    const page = open();
    page.says({ queue_deadline: new Date(NOW + 60_000).toISOString() });
    page.sent.follow();
    await settle(330_000);
    expect(page.asked).toEqual([0, 65, 70, 80, 100, 140, 200, 260, 320]);
    page.says({ status: 'failed', failure: 'queue_timeout' });
    await settle(60_000);
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'ended', outcome: 'expired' } }]);
    await settle(600_000);
    expect(page.asked).toHaveLength(10);
  });

  it('is asked for once a minute while a person has to review it', async () => {
    const page = open();
    page.says({ status: 'in_progress', review_required: true, turn_sequence: 12 });
    page.sent.follow();
    await settle(3_600_000);
    expect(page.asked.length).toBeLessThan(66);
    expect(page.asked.at(-1)! - page.asked.at(-2)!).toBe(60);
  });

  it('is not asked for while its turn runs, and soon after that', async () => {
    const page = open();
    page.says({ status: 'in_progress', turn_sequence: 12 });
    const messages = [row(13, 'Hello', '12')];
    page.sent.showConversation({ messages, cursor: 13, activeRunId: '12' });
    await settle(600_000);
    expect(page.asked).toEqual([0]);
    page.sent.showConversation({ messages, cursor: 15 });
    await settle(5000);
    expect(page.asked).toEqual([0, 600, 605]);
  });

  it('is asked for by the person who pressed, also if the page asks already', async () => {
    const page = open();
    const status = vi.fn(async () => command({ status: 'completed', turn_sequence: 12 }));
    page.sent.showConversation({ messages: [], cursor: 13 });
    page.sent.follow();
    await page.sent.ask({ check: async () => {}, status, readable: async () => true });
    expect(status).toHaveBeenCalledOnce();
    expect(page.messages()).toEqual([]);
  });

  it('is not asked for while nobody can see the page, and once when it is back', async () => {
    const page = open();
    page.sent.permit(false);
    page.sent.follow();
    page.sent.showConversation({ messages: [row(11, 'One')], cursor: 11 });
    await settle(600_000);
    expect(page.asked).toEqual([]);
    page.sent.permit(true);
    await settle(1000);
    expect(page.asked).toEqual([600]);

    // It is not due yet when the page is back. A short look elsewhere asks nothing.
    page.sent.permit(false);
    await settle(1000);
    page.sent.permit(true);
    await settle(2999);
    expect(page.asked).toEqual([600]);
    await settle(1);
    expect(page.asked).toEqual([600, 605]);
  });

  it('counts also if it comes when nobody can see the page any more', async () => {
    const page = open();
    const answer = deferred<V2CommandStatus>();
    const status = vi.fn(() => answer.promise);
    const pressed = page.sent.ask({ check: async () => {}, status, readable: async () => true });
    await settle();
    page.sent.permit(false);
    answer.resolve(command({ status: 'failed', failure: 'queue_timeout' }));
    await pressed;
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'ended', outcome: 'expired' } }]);
    page.sent.permit(true);
    await settle(600_000);
    expect(page.asked).toEqual([]);
  });

  it('is asked for only after the time that the server named, for every message', async () => {
    const second = { phase: 'accepted', commandId: 'cmd-2' } as const;
    const page = open([accepted, { ...accepted, id: 'key-2', delivery: second }]);
    page.fails.status = new ApiError(429, 'Busy', 'rate_limited', undefined, 30_000);
    page.sent.follow();
    await settle(29_999);
    expect(page.asked).toEqual([0]);
    page.fails.status = undefined;
    await settle(1);
    expect(page.asked).toEqual([0, 30, 30]);
  });

  it.each([
    ['the check of the account', 'check', []],
    ['the read of the Agent', 'readable', [0]],
  ] as const)('waits also for a time that %s has named', async (_, request, before) => {
    const page = open();
    page.fails.status = new ApiError(404, 'Not found', 'response_not_found');
    page.fails[request] = new ApiError(429, 'Busy', 'rate_limited', undefined, 30_000);
    page.sent.follow();
    await settle(29_999);
    expect(page.asked).toEqual(before);
    page.fails.status = undefined;
    page.fails[request] = undefined;
    await settle(1);
    expect(page.asked).toEqual([...before, 30]);
  });

  it('waits also for a time that the server has named for sending', async () => {
    const lost: InputMessage = { ...accepted, id: 'key-2', delivery: { phase: 'unconfirmed' } };
    const page = open([accepted, lost]);
    const result = { state: 'unconfirmed', retryAt: NOW + 30_000 } as const;
    page.report({ type: 'asked', id: 'key-2' });
    page.report({ type: 'answered', id: 'key-2', result });
    page.sent.follow();
    await settle(29_999);
    expect(page.asked).toEqual([]);
    await settle(1);
    expect(page.asked).toEqual([30]);
  });

  it('is asked for only after the messages without an answer are looked up', async () => {
    const lost: InputMessage = { ...accepted, id: 'key-2', delivery: { phase: 'unconfirmed' } };
    const page = open([accepted, lost]);
    const found = deferred<boolean>();
    page.lookUp.mockReturnValueOnce(found.promise);
    page.sent.lookUpAll();
    await settle();
    expect(page.asked).toEqual([]);
    const result = { state: 'accepted', commandId: 'cmd-2' } as const;
    page.report({ type: 'answered', id: 'key-2', result, byItself: true });
    found.resolve(true);
    await settle();
    expect(page.lookUp.mock.calls).toEqual([['key-2']]);
    // Also for the one that was just found.
    expect(page.asked).toEqual([0, 0]);
  });

  it('waits only for the named time when a question about another message has no answer', async () => {
    vi.spyOn(Math, 'random').mockReturnValue(0);
    const lost: InputMessage = { ...accepted, id: 'key-2', delivery: { phase: 'unconfirmed' } };
    const page = open([accepted, lost]);
    const lookedUp: number[] = [];
    page.lookUp.mockImplementation(async () => {
      lookedUp.push((Date.now() - NOW) / 1000);
      throw new ApiError(503, 'Unavailable', 'response_unavailable', undefined, 2000);
    });
    page.sent.lookUpAll();
    page.sent.follow();
    await settle(40_000);
    expect(lookedUp).toEqual([0, 2, 4, 8, 16, 32]);
    // Their questions go out together, so one of these does not ask for the account again.
    expect(page.asked).toEqual([6, 10, 18, 34]);
    vi.restoreAllMocks();
  });

  it('is asked for only if the list does not have the message', async () => {
    const second = { phase: 'accepted', commandId: 'cmd-2' } as const;
    const page = open([accepted, { ...accepted, id: 'key-2', delivery: second }], true);
    const listed = { commandId: 'cmd-1', responseId: 'resp-1', revision: 1, text: 'Hello' };
    const status = vi.spyOn(page.questions, 'status');
    const asked = () => status.mock.calls.splice(0).map(([commandId]) => commandId);
    page.says({ status: 'completed', turn_sequence: 12 });
    page.sent.showConversation({ messages: [], cursor: 11 });
    await settle(600_000);
    expect(asked()).toEqual([]);

    page.sent.showList([listed]);
    await settle();
    expect(asked()).toEqual(['cmd-2']);
    page.sent.showConversation({ messages: [], cursor: 13, activeRunId: '12' });
    await settle();
    expect(asked()).toEqual(['cmd-2']);
    // The same list again tells nothing new.
    page.sent.showList([listed]);
    await settle(600_000);
    expect(asked()).toEqual([]);
    // Neither does one that could not be read.
    page.sent.showList();
    await settle(600_000);
    expect(asked()).toEqual([]);
    page.sent.showList([]);
    await settle();
    expect(asked()).toEqual(['cmd-1']);
    expect(page.messages()).toEqual([]);
  });

  it('is asked for with every list that may name it, until there is an answer', async () => {
    const lost: InputMessage = { ...accepted, delivery: { phase: 'unconfirmed' } };
    const listed = { commandId: 'cmd-9', responseId: 'resp-9', revision: 1, text: 'Hello' };
    const page = open([lost], true);
    const lookUps = () => page.lookUp.mock.calls.splice(0).map(([id]) => id);
    page.sent.showList([]);
    await settle(600_000);
    expect(lookUps()).toEqual([]);
    // A question without an answer has no pause of its own. The next list brings the next one.
    for (const minutes of [1, 10]) {
      page.sent.showList([listed]);
      await settle(minutes * 60_000);
      expect(lookUps()).toEqual(['key-1']);
    }
    // One that could not be read names nothing.
    page.sent.showList();
    await settle(600_000);
    expect(lookUps()).toEqual([]);
    page.sent.hold(Date.now() + 30_000);
    page.sent.showList([listed]);
    await settle(29_000);
    expect(lookUps()).toEqual([]);
    await settle(1_000);
    expect(lookUps()).toEqual(['key-1']);

    const result = { state: 'unconfirmed', others: ['cmd-9'] } as const;
    page.report({ type: 'answered', id: 'key-1', result, byItself: true });
    page.sent.showList([listed]);
    await settle(600_000);
    expect(lookUps()).toEqual([]);
  });

  it('is asked for with every list after its text is shown, if no question had an answer', async () => {
    const lost: InputMessage = { ...accepted, delivery: { phase: 'unconfirmed' } };
    const page = open([lost], true);
    const lookUps = () => page.lookUp.mock.calls.splice(0).map(([id]) => id);
    page.lookUp.mockResolvedValue(false);
    page.sent.showList([]);
    await settle();
    expect(lookUps()).toEqual([]);
    page.sent.showConversation({ messages: [row(11, 'Hello', '11')], cursor: 11 });
    await settle(600_000);
    expect(lookUps()).toEqual(['key-1']);
    page.sent.showList([]);
    await settle(600_000);
    expect(lookUps()).toEqual(['key-1']);
    // One that could not be read brings nothing, because the server has trouble.
    page.sent.showList();
    await settle(600_000);
    expect(lookUps()).toEqual([]);
    // An answer is an answer, also if the server does not know the key.
    page.lookUp.mockResolvedValue(true);
    page.sent.showList([]);
    await settle();
    expect(lookUps()).toEqual(['key-1']);
    page.sent.showList([]);
    await settle(600_000);
    expect(lookUps()).toEqual([]);
  });

  it('is not asked for because of an interruption, about which there is no question', async () => {
    const interruption: InputMessage = {
      ...accepted,
      id: 'key-2',
      request: { kind: 'interrupt', responseId: 'resp-1', turn: 9, revision: 2 },
      delivery: { phase: 'unconfirmed' },
      // Two equal ones, and the person has put the other one away.
      doubled: true,
    };
    const page = open([{ ...accepted, text: 'First' }, interruption], true);
    page.lookUp.mockResolvedValue(false);
    page.sent.showConversation({ messages: [row(11, 'Hello', '11')], cursor: 11 });
    page.sent.showList([]);
    await settle();
    const { length } = page.asked;
    for (const rows of [[], [], []]) {
      page.sent.showList(rows);
      await settle();
    }
    expect(page.messages()).toHaveLength(2);
    expect(page.lookUp).not.toHaveBeenCalled();
    expect(page.asked).toHaveLength(length);
  });

  it('is asked for after a first list that could not be read', async () => {
    const lost: InputMessage = { ...accepted, id: 'key-2', delivery: { phase: 'unconfirmed' } };
    const page = open([accepted, lost], true);
    page.sent.follow();
    await settle();
    expect(page.asked).toEqual([]);
    // It has no pauses of its own. Only the next attempt of the list brings the next question.
    for (const failed of [1, 2, 3]) {
      page.sent.showList();
      await settle(failed * 10_000);
    }
    expect(page.asked).toEqual([0]);
    page.report({ type: 'asked', id: 'key-2' });
    page.report({
      type: 'answered',
      id: 'key-2',
      result: { state: 'accepted', commandId: 'cmd-2' },
    });
    for (const attempt of [1, 2]) {
      page.sent.listStarts();
      page.sent.showList();
      await settle(attempt * 60_000);
    }
    expect(page.asked).toEqual([0, 60, 60, 120, 120]);
  });

  it('is asked for with the list also if it waits, but only while the list cannot be read', async () => {
    const listed = { commandId: 'cmd-1', responseId: 'resp-1', revision: 1, text: 'Hello' };
    const page = open([accepted], true);
    page.sent.showList([listed]);
    page.sent.listStarts();
    page.sent.showList();
    await settle(60_000);
    expect(page.asked).toEqual([]);
    page.sent.listStarts();
    page.sent.showList();
    await settle(60_000);
    expect(page.asked).toEqual([60]);
    page.says({ status: 'failed', failure: 'queue_timeout' } as Partial<V2CommandStatus>);
    page.sent.listStarts();
    await settle();
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'ended', outcome: 'expired' } }]);
  });

  it('is not asked for while the list of reviews names a message from elsewhere', async () => {
    const page = open([], true);
    page.sent.showList([]);
    expect(page.sent.showReviews(['cmd-9'])).toBe(true);
    page.sent.showConversation({ messages: [row(11, 'Hello', '10')], cursor: 11 });
    await settle(600_000);
    expect(page.asked).toEqual([]);
    // It is no longer there, so only its status says why.
    page.says({ status: 'completed', turn_sequence: 10 });
    expect(page.sent.showReviews([])).toBe(false);
    await settle();
    expect(page.asked).toEqual([600]);
    expect(page.messages()).toEqual([]);
    // One of this tab is asked about, because its end matters here.
    const own = open([accepted], true);
    own.sent.showList([]);
    await settle();
    own.sent.reviewsLeave();
    expect(own.sent.showReviews(['cmd-1'])).toBe(false);
    await settle(5000);
    expect(own.asked).toEqual([600, 605]);
  });

  it.each([
    ['of this tab', accepted],
    ['from elsewhere', { id: 'cmd-1', text: 'Hello', delivery: accepted.delivery } as InputMessage],
  ])('is newer than a list of reviews that was asked for before it: %s', async (_, message) => {
    const page = open([message], true);
    const notice = () => page.messages()[0]!.delivery;
    page.sent.showList([]);
    page.sent.reviewsLeave();
    await settle();
    expect(page.asked).toEqual([0]);
    page.sent.showReviews(['cmd-1']);
    expect(notice()).not.toHaveProperty('notice', 'review');
    // The next list knows more than that status.
    page.sent.reviewsLeave();
    page.sent.showReviews(['cmd-1']);
    expect(notice()).toHaveProperty('notice', 'review');
  });

  it.each([
    ['of this tab', [accepted]],
    [
      'from elsewhere',
      [{ id: 'cmd-1', text: 'Hello', delivery: { phase: 'accepted', commandId: 'cmd-1' } }],
    ],
  ] as const)('is enough to say that a message %s needs a look', async (_, messages) => {
    // The list of the reviews can leave one out for as long as it waits for its owner.
    const page = open([...messages], true);
    page.says({ status: 'in_progress', review_required: true });
    page.sent.showList([]);
    await settle();
    for (const later of [30_000, 30_000, 600_000]) {
      page.sent.showReviews([]);
      await settle(later);
      expect(page.messages()).toMatchObject([{ delivery: { notice: 'review' } }]);
    }
  });

  it('is not asked for before a time that the server named for the list, and the reverse', async () => {
    const page = open([accepted], true);
    page.sent.showList();
    await settle();
    expect(page.asked).toEqual([0]);
    page.sent.hold(NOW + 40_000);
    expect(page.state().statusRetryAt).toBe(NOW + 40_000);
    page.sent.listStarts();
    await settle(39_999);
    expect(page.asked).toEqual([0]);
    page.fails.status = new ApiError(429, 'Busy', 'rate_limited', undefined, 30_000);
    await settle(1);
    expect(page.asked).toEqual([0, 40]);
    expect(page.hold).toHaveBeenCalledExactlyOnceWith(NOW + 70_000);
  });

  it('is asked for once a minute while the conversation stays behind', async () => {
    const page = open();
    page.says({ status: 'completed', turn_sequence: 12, observed_cursor: 15 });
    page.sent.showConversation({ messages: [row(11, 'One')], cursor: 11 });
    await settle(200_000);
    expect(page.asked).toEqual([0, 5, 15, 35, 75, 135, 195]);
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'accepted' } }]);
  });

  it('gives the turn to the message that started it, not to one that came into it', async () => {
    const steering: InputMessage = {
      ...accepted,
      id: 'key-2',
      text: 'And this',
      request: { kind: 'steer', responseId: 'resp-1', turn: 12, revision: 2 },
      delivery: { phase: 'accepted', commandId: 'cmd-2' },
    };
    const page = open([accepted, steering]);
    page.says({ status: 'in_progress', turn_sequence: 12 });
    page.sent.showConversation({
      messages: [row(13, 'Hello', '12')],
      cursor: 13,
      activeRunId: '12',
    });
    await settle();
    expect(page.messages()).toMatchObject([
      { id: 'key-1', text: '', delivery: { started: true } },
      { id: 'key-2', text: 'And this' },
    ]);
  });

  it('is not asked for any more after the page has closed', async () => {
    const page = open();
    page.sent.follow();
    await settle();
    page.sent.close();
    await settle(600_000);
    expect(page.asked).toHaveLength(1);
  });

  it('lets nobody wait for an answer after the page has closed', async () => {
    const page = open();
    page.sent.permit(false);
    const status = vi.fn(async () => command({}));
    const pressed = page.sent.ask({ check: async () => {}, status, readable: async () => true });
    page.sent.close();
    await pressed;
    expect(status).not.toHaveBeenCalled();
  });

  it('is not asked for either when the page closes between two messages', async () => {
    const second = { phase: 'accepted', commandId: 'cmd-2' } as const;
    const page = open([accepted, { ...accepted, id: 'key-2', delivery: second }]);
    const status = vi.fn(async () => {
      page.sent.close();
      return command({});
    });
    await page.sent.ask({ check: async () => {}, status, readable: async () => true });
    expect(status).toHaveBeenCalledOnce();
  });
});

describe('without a question for what became of a message', () => {
  /** The older protocol names the turn of a message instead of its command. */
  const inTurn12: InputMessage = {
    ...accepted,
    delivery: { phase: 'accepted', commandId: '12' },
  };
  const started = { messages: [row(13, 'Hello', '12')], cursor: 13, activeRunId: '12' };

  it('it stands there as sent until the conversation shows its turn, and then it is over', async () => {
    const page = open([inTurn12], false, false);
    page.sent.showConversation({ messages: [row(11, 'Hello', '10')], cursor: 12 });
    page.sent.follow();
    await settle(600_000);
    expect(page.messages()).toMatchObject([{ text: 'Hello', delivery: { phase: 'accepted' } }]);
    page.sent.showConversation(started);
    expect(page.messages()).toEqual([]);
    expect(page.asked).toEqual([]);
  });

  it('it is over at once if the conversation was faster than the answer', async () => {
    const waiting: InputMessage = { ...accepted, delivery: { phase: 'unconfirmed' } };
    const page = open([waiting], false, false);
    page.lookUp.mockImplementation(async (id) => {
      const result = { state: 'accepted', commandId: '12' } as const;
      page.report({ type: 'answered', id, result });
      return true;
    });
    // The text says that this may be the message, so it is asked for again.
    page.sent.showConversation(started);
    await settle();
    expect(page.lookUp).toHaveBeenCalledWith('key-1');
    expect(page.messages()).toEqual([]);
  });
});
