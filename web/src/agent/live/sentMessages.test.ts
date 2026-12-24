import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { V2CommandStatus } from '@cma/client';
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

function open(
  messages = [accepted],
  endOf?: ConstructorParameters<typeof SentMessages>[2]['endOf'],
) {
  const store = new InputStore(
    { read: () => savedInput({ ...noInput, messages }), write: () => {} },
    () => 'sign-in-1',
    () => false,
  );
  let answer = command({});
  /** The seconds at which the status was asked for. */
  const asked: number[] = [];
  const questions: StatusServer = {
    check: async () => {},
    status: async () => {
      asked.push((Date.now() - NOW) / 1000);
      return answer;
    },
    readable: async () => true,
  };
  const perhaps = vi.fn();
  const sent = new SentMessages(store, questions, { onPerhapsShown: perhaps, endOf });
  return {
    sent,
    asked,
    perhaps,
    says: (given: Partial<V2CommandStatus>) => void (answer = command(given)),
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

  it('can be a message that has no answer yet', () => {
    const page = open([{ ...accepted, delivery: { phase: 'unconfirmed' } }]);
    page.sent.showConversation({ messages: [row(9, 'Something else')], cursor: 9 });
    expect(page.perhaps).not.toHaveBeenCalled();
    page.sent.showConversation({ messages: [row(9, 'x'), row(11, 'Hello')], cursor: 11 });
    expect(page.perhaps.mock.calls).toEqual([['key-1']]);
  });
});

describe('the status of a message', () => {
  it('is asked for again after its time to wait, with growing pauses, until it is final', async () => {
    const page = open();
    page.says({ queue_deadline: new Date(NOW + 60_000).toISOString() });
    void page.sent.follow();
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
    void page.sent.follow();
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
    const quiet = page.sent.follow();
    await page.sent.follow({ check: async () => {}, status, readable: async () => true });
    await quiet;
    expect(status).toHaveBeenCalledOnce();
  });

  it('is not asked for any more after the page has closed', async () => {
    const page = open();
    await page.sent.follow();
    page.sent.close();
    await settle(600_000);
    expect(page.asked).toHaveLength(1);
  });

  it('is not asked for either when the page closes between two messages', async () => {
    const second = { phase: 'accepted', commandId: 'cmd-2' } as const;
    const page = open([accepted, { ...accepted, id: 'key-2', delivery: second }]);
    const status = vi.fn(async () => {
      page.sent.close();
      return command({});
    });
    await page.sent.follow({ check: async () => {}, status, readable: async () => true });
    expect(status).toHaveBeenCalledOnce();
  });

  it('means what the server says, or what the page says about it', async () => {
    const removed = { status: 'cancelled' } as const;
    const plain = open();
    plain.says(removed);
    await plain.sent.follow();
    expect(plain.messages()).toEqual([]);
    const page = open([accepted], (end, { turn_sequence: turn }) =>
      end === 'removed' && turn === null ? 'cancelled' : end,
    );
    page.says(removed);
    await page.sent.follow();
    expect(page.messages()).toMatchObject([{ delivery: { phase: 'ended', outcome: 'cancelled' } }]);
  });
});
