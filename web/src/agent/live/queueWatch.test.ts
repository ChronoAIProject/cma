import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, TransportError } from '@cma/client';
import { deferred } from '../../data/testing/deferred.test-support';
import { AGENT_TRANSCRIPT } from '../../test/agent';
import { conversationFromTranscript } from '../conversation';
import type { ConversationState } from '../model';
import { harness, json } from '../transport/controller.fixture';
import { IdentityChangedError } from '../transport/identity';
import { messageQueue } from '../transport/messageQueue';
import type { Queue } from './connection';
import type { QueueRow } from './input';
import { QueueWatch, type QueueOwner } from './queueWatch';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
  vi.setSystemTime(0);
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const advance = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const row = (revision = 1, commandId = 'cmd_1'): QueueRow => ({
  commandId,
  responseId: `resp_of_${commandId}`,
  revision,
  text: 'Then the tests',
});
const running = {
  activeRunId: '2',
  responseBinding: { responseId: 'resp_2', commandId: 'cmd_2', turnSequence: 2 },
} satisfies Partial<ConversationState>;
const ended = { activeRunId: undefined, responseBinding: undefined };
const busy = (named?: number) => new ApiError(429, 'Busy', 'rate_limited', undefined, named);
const down = () => new ApiError(503, 'Unavailable');

/** The page of an Agent. `open` is the moment in which somebody sees it, `show` ends its load. */
function prepare(before: Partial<ConversationState> = {}, accountCheckMs = 0, loaded = true) {
  let conversation: ConversationState = {
    ...conversationFromTranscript(AGENT_TRANSCRIPT),
    ...ended,
    ...before,
  };
  const readAt: number[] = [];
  const reviewedAt: number[] = [];
  const answer = vi.fn<Queue['list']>(async () => []);
  const reviews = vi.fn<Queue['reviews']>(async () => []);
  const queue: Queue = {
    list: async (signal, leaves) => {
      if (accountCheckMs) await new Promise((done) => setTimeout(done, accountCheckMs));
      leaves!();
      readAt.push(Date.now());
      return answer(signal);
    },
    reviews: async (signal, leaves) => {
      if (accountCheckMs) await new Promise((done) => setTimeout(done, accountCheckMs));
      leaves!();
      reviewedAt.push(Date.now());
      return reviews(signal);
    },
  };
  const owner = {
    queue: vi.fn<QueueOwner['queue']>(() => queue),
    showList: vi.fn<QueueOwner['showList']>(),
    listStarts: vi.fn<QueueOwner['listStarts']>(),
    reviewsLeave: vi.fn<QueueOwner['reviewsLeave']>(),
    held: vi.fn<QueueOwner['held']>(),
    showReviews: vi.fn<QueueOwner['showReviews']>(() => false),
    worksForUs: vi.fn(() => false),
    changed: vi.fn(),
    identityChanged: vi.fn((error: unknown): boolean => {
      if (!(error instanceof IdentityChangedError)) return false;
      watch.close();
      return true;
    }),
  };
  const watch = new QueueWatch(owner);
  const show = (change: Partial<ConversationState> = {}) => {
    conversation = { ...conversation, ...change };
    watch.showConversation(conversation);
  };
  const write = (sequence: number) => {
    const message = { ...conversation.messages.find(({ role }) => role === 'user')!, sequence };
    show({ messages: [...conversation.messages, message] });
  };
  const otherStatus = () =>
    show({ agentStatus: conversation.agentStatus === 'paused' ? 'ready' : 'paused' });
  if (loaded) show();
  const open = async (epoch = 1) => {
    watch.permit(epoch);
    await advance();
  };
  return { ...owner, watch, show, write, otherStatus, open, readAt, reviewedAt, answer, reviews };
}

describe('when the list is read', () => {
  it('reads nothing before somebody sees the page, then once if nothing waits or runs', async () => {
    const h = prepare();
    h.watch.refresh();
    await advance(5000);
    expect(h.readAt).toEqual([]);
    await h.open();
    await advance(60_000);
    expect(h.readAt).toEqual([5000]);
    expect(h.showList.mock.calls).toEqual([[[]]]);
  });

  it('reads again soon after a change of the list, and more slowly without one', async () => {
    const h = prepare();
    h.answer.mockImplementation(async () => [row(Date.now() < 20_000 ? 1 : 2)]);
    await h.open();
    await advance(35_000);
    expect(h.readAt).toEqual([0, 2000, 12_000, 22_000, 24_000, 34_000]);
  });

  it('keeps reading an empty list only while a reply runs', async () => {
    const h = prepare(running);
    await h.open();
    await advance(25_000);
    expect(h.readAt).toEqual([0, 10_000, 20_000]);
    h.show(ended);
    await advance(60_000);
    expect(h.readAt).toEqual([0, 10_000, 20_000, 25_000]);
  });

  it.each([
    ['a message was accepted', (h: ReturnType<typeof prepare>) => h.watch.refresh()],
    ['a reply starts', (h: ReturnType<typeof prepare>) => h.show(running)],
  ])('reads at once when %s, and does not show an older answer', async (_, happens) => {
    const h = prepare();
    const older = deferred<readonly QueueRow[]>();
    h.answer.mockReturnValueOnce(older.promise).mockResolvedValue([row()]);
    await h.open();
    await advance(500);
    happens(h);
    await advance(500);
    expect(h.readAt).toEqual([0]);
    older.resolve([]);
    await advance();
    expect(h.readAt).toEqual([0, 1000]);
    expect(h.showList.mock.calls).toEqual([[[row()]]]);
    await advance(1000);
    // Whatever is accepted during a reading costs one more, not one each.
    for (let accepted = 0; accepted < 3; accepted += 1) h.watch.refresh();
    await advance();
    expect(h.readAt).toEqual([0, 1000, 2000, 2000]);
  });

  it.each([
    ['a message of a person', (h: ReturnType<typeof prepare>) => h.write(90 + h.readAt.length)],
    ['another status of the Agent', (h: ReturnType<typeof prepare>) => h.otherStatus()],
  ])('keeps a pause before it reads because of %s', async (_, happens) => {
    const h = prepare();
    await h.open();
    await advance(500);
    happens(h);
    await advance(1499);
    expect(h.readAt).toEqual([0]);
    await advance(10_000);
    expect(h.readAt).toEqual([0, 2000]);
    happens(h);
    await advance();
    expect(h.readAt).toEqual([0, 2000, 11_999]);
    // One that comes during a reading is not lost, and the answer is shown.
    const slow = deferred<readonly QueueRow[]>();
    h.answer.mockReturnValueOnce(slow.promise);
    h.watch.refresh();
    happens(h);
    h.showList.mockClear();
    slow.resolve([]);
    await advance(1999);
    expect(h.showList).toHaveBeenCalledOnce();
    expect(h.readAt).toHaveLength(4);
    await advance(1);
    expect(h.readAt).toHaveLength(5);
  });

  it('reads once for all that happens before its request leaves', async () => {
    const h = prepare({}, 100);
    await h.open();
    await advance(100);
    expect(h.readAt).toEqual([100]);
    await advance(5000);
    // A stream that comes back brings a whole reply in one moment.
    h.show(running);
    h.write(90);
    h.show(ended);
    h.watch.refresh();
    await advance(60_000);
    expect(h.readAt).toEqual([100, 5200]);
    expect(h.reviewedAt).toEqual([100, 5200]);
    // From then on the answer can be older than what happens.
    h.watch.refresh();
    await advance(100);
    const slow = deferred<readonly QueueRow[]>();
    h.answer.mockReturnValueOnce(slow.promise);
    h.watch.refresh();
    await advance(100);
    h.watch.refresh();
    slow.resolve([]);
    await advance(100);
    expect(h.readAt).toHaveLength(5);
  });

  it.each([
    ['starts', ended, running, [100, 10_200, 20_300]],
    ['ends', running, ended, [100]],
  ])(
    'goes on with the reply that %s before the request leaves',
    async (_, before, then, readAt) => {
      const h = prepare(before, 100);
      await h.open();
      h.show(then);
      await advance(25_000);
      expect(h.readAt).toEqual(readAt);
    },
  );

  it('takes what the load finds out for no news, and goes on while a reply runs', async () => {
    const h = prepare(running, 0, false);
    await h.open();
    await advance(500);
    h.show();
    await advance(9999);
    expect(h.readAt).toEqual([0]);
    await advance(10_001);
    expect(h.readAt).toEqual([0, 10_500, 20_500]);
    expect(h.reviewedAt).toEqual([0]);
  });

  it('shows an answer although the load finds a running reply meanwhile', async () => {
    const h = prepare(running, 0, false);
    const slow = deferred<readonly QueueRow[]>();
    h.answer.mockReturnValueOnce(slow.promise);
    await h.open();
    h.show();
    slow.resolve([row()]);
    await advance();
    expect(h.showList.mock.calls).toEqual([[[row()]]]);
    expect(h.readAt).toEqual([0]);
  });

  it('shows an answer although a whole reply has come and gone meanwhile', async () => {
    const h = prepare();
    const slow = deferred<readonly QueueRow[]>();
    h.answer.mockReturnValueOnce(slow.promise);
    await h.open();
    await advance(500);
    h.show(running);
    h.write(90);
    h.show(ended);
    slow.resolve([row()]);
    await advance();
    expect(h.showList.mock.calls).toEqual([[[row()]]]);
    await advance(1999);
    expect(h.readAt).toEqual([0]);
    await advance(1);
    expect(h.readAt).toEqual([0, 2500]);
  });

  it('does not read more often because of messages and status while it reads anyway', async () => {
    const h = prepare(running);
    await h.open();
    for (let second = 1; second <= 30; second += 1) {
      h.write(100 + second);
      await advance(1000);
    }
    expect(h.readAt).toEqual([0, 10_000, 20_000, 30_000]);
  });

  it('takes no notice of the parts of an answer', async () => {
    const h = prepare();
    await h.open();
    for (let cursor = 100; cursor < 110; cursor += 1) h.show({ cursor });
    await advance(60_000);
    expect(h.readAt).toEqual([0]);
  });
});

describe('who may read', () => {
  it('reads nothing for a hidden page and once on each return', async () => {
    const h = prepare(running);
    await h.open();
    h.watch.permit();
    h.watch.refresh();
    await advance(60_000);
    expect(h.readAt).toEqual([0]);
    await h.open();
    await h.open();
    expect(h.readAt).toEqual([0, 60_000]);
    expect(h.reviewedAt).toEqual([0]);
  });

  it('reads again what leaving the page has cut off', async () => {
    const h = prepare();
    h.answer.mockReturnValueOnce(new Promise(() => {}));
    h.reviews.mockReturnValueOnce(new Promise(() => {}));
    await h.open();
    h.watch.permit();
    expect(h.answer.mock.calls[0]![0].aborted).toBe(true);
    expect(h.reviews.mock.calls[0]![0].aborted).toBe(true);
    await advance(1000);
    await h.open();
    expect(h.readAt).toEqual([0, 1000]);
    expect(h.reviewedAt).toEqual([0, 1000]);
    expect(h.showList).toHaveBeenCalledOnce();
  });

  it.each(['with other rights', 'after another Agent'])(
    'reads both anew %s, and a late answer shows nothing',
    async (change) => {
      const h = prepare();
      const late = deferred<readonly QueueRow[]>();
      const lateReviews = deferred<readonly string[]>();
      h.answer.mockReturnValueOnce(late.promise);
      h.reviews.mockReturnValueOnce(lateReviews.promise);
      await h.open();
      if (change === 'after another Agent') h.watch.close();
      await advance(1000);
      await h.open(change === 'with other rights' ? 2 : 1);
      late.resolve([row()]);
      lateReviews.resolve(['cmd_9']);
      await advance();
      expect(h.readAt).toEqual([0, 1000]);
      expect(h.reviewedAt).toEqual([0, 1000]);
      expect(h.showList.mock.calls).toEqual([[[]]]);
      expect(h.showReviews.mock.calls).toEqual([[[]]]);
    },
  );

  it('ends with the first answer for another account', async () => {
    const h = prepare(running);
    h.answer.mockRejectedValueOnce(new IdentityChangedError());
    await h.open();
    await advance(60_000);
    expect(h.readAt).toEqual([0]);
    expect(h.showList).not.toHaveBeenCalled();
    expect(h.watch.unreadable).toBe(false);
  });

  it('reads nothing in the older protocol', async () => {
    const h = prepare(running);
    h.queue.mockReturnValue(undefined);
    await h.open();
    h.watch.refresh();
    await advance(60_000);
    expect(h.readAt).toEqual([]);
    expect(h.reviewedAt).toEqual([]);
  });
});

describe('a list that cannot be read', () => {
  it('waits longer after each failure and says so until it was read', async () => {
    const h = prepare();
    h.answer.mockRejectedValue(down());
    await h.open();
    expect(h.watch.unreadable).toBe(true);
    // Nothing else brings the next attempt forward.
    h.watch.refresh();
    h.watch.lookAgain();
    h.write(99);
    await advance(30_000);
    expect(h.readAt).toEqual([0, 2000, 6000, 14_000, 24_000]);
    expect(h.showList.mock.calls).toEqual(h.readAt.map(() => []));
    expect(h.changed).toHaveBeenCalledOnce();
    h.answer.mockResolvedValueOnce([row()]);
    await advance(4000);
    expect(h.watch.unreadable).toBe(false);
    expect(h.changed).toHaveBeenCalledTimes(2);
    expect(h.showList).toHaveBeenLastCalledWith([row()]);
    await advance(10_000);
    expect(h.readAt.slice(5)).toEqual([34_000, 36_000, 40_000]);
  });

  it('waits for the time that the server named, also after another Agent', async () => {
    const h = prepare();
    const first = deferred<never>();
    h.answer.mockReturnValueOnce(first.promise);
    await h.open();
    h.watch.refresh();
    first.reject(busy(15_000));
    await advance(5000);
    h.watch.close();
    expect(h.watch.unreadable).toBe(false);
    await h.open();
    await advance(9999);
    expect(h.readAt).toEqual([0]);
    await advance(1);
    expect(h.readAt).toEqual([0, 15_000]);
  });

  it('tells the owner about each attempt in the step in which it starts', async () => {
    const h = prepare();
    const readBefore: number[] = [];
    h.listStarts.mockImplementation(() => void readBefore.push(h.readAt.length));
    h.answer.mockRejectedValueOnce(down()).mockRejectedValueOnce(new ApiError(404, 'Not found'));
    h.answer.mockResolvedValue([]);
    await h.open();
    await advance(60_000);
    expect(h.readAt).toEqual([0, 2000, 32_000]);
    // Before the request, so that other questions share its checks of the account.
    expect(readBefore).toEqual([0, 1, 2]);
  });

  it('shares a time that the server named for this or for another question', async () => {
    const h = prepare();
    h.answer.mockRejectedValueOnce(busy(15_000)).mockRejectedValueOnce(down());
    await h.open();
    expect(h.held).toHaveBeenCalledExactlyOnceWith(15_000);
    await advance(15_000);
    expect(h.readAt).toEqual([0, 15_000]);
    expect(h.held).toHaveBeenCalledOnce();
    h.watch.hold(50_000);
    await advance(34_999);
    expect(h.readAt).toEqual([0, 15_000]);
    await advance(1);
    expect(h.readAt).toEqual([0, 15_000, 50_000]);
  });

  it('says nothing if the server does not know the list, and asks again later', async () => {
    const h = prepare(running);
    h.answer.mockRejectedValue(new ApiError(404, 'Not found'));
    await h.open();
    expect(h.showList.mock.calls).toEqual([[]]);
    expect(h.watch.unreadable).toBe(false);
    await advance(30_000);
    expect(h.readAt).toEqual([0, 30_000]);
    h.write(99);
    await advance(2000);
    expect(h.readAt).toEqual([0, 30_000, 32_000]);
    h.watch.lookAgain();
    await advance();
    expect(h.readAt).toEqual([0, 30_000, 32_000, 32_000]);
    expect(h.changed).not.toHaveBeenCalled();
  });

  it('keeps an earlier failure in view while the server does not know the list', async () => {
    const h = prepare();
    h.answer.mockRejectedValueOnce(down()).mockRejectedValueOnce(new ApiError(404, 'Not found'));
    await h.open();
    await advance(2000);
    expect(h.readAt).toEqual([0, 2000]);
    expect(h.watch.unreadable).toBe(true);
    await advance(30_000);
    expect(h.watch.unreadable).toBe(false);
  });

  it('does not hold anybody back if the list never answers', async () => {
    const h = prepare();
    const service = harness();
    const session = (await service.client.agentTransport!.open('agt_1'))!;
    service.fetch.mockImplementation(
      (_, init) =>
        new Promise((_, reject) => {
          init!.signal!.addEventListener('abort', () => reject(init!.signal!.reason as Error));
        }),
    );
    h.queue.mockReturnValue(messageQueue(session));
    await h.open();
    await advance(29_999);
    expect(h.showList).not.toHaveBeenCalled();
    await advance(1);
    expect(h.showList.mock.calls).toEqual([[]]);
    expect(h.watch.unreadable).toBe(true);
  });
});

describe('a person asks', () => {
  it('reads at once, and a list that is being read is recent enough', async () => {
    const h = prepare();
    const slow = deferred<readonly QueueRow[]>();
    h.answer.mockReturnValueOnce(slow.promise);
    await h.open();
    h.watch.lookAgain();
    slow.resolve([row()]);
    await advance(300);
    expect(h.readAt).toEqual([0]);
    expect(h.showList).toHaveBeenCalledOnce();
    h.watch.lookAgain();
    await advance();
    expect(h.readAt).toEqual([0, 300]);
    expect(h.reviewedAt).toHaveLength(3);
  });
});

describe('messages that need a look', () => {
  it('asks when the page opens and when a reply starts or ends', async () => {
    const h = prepare();
    h.reviews.mockResolvedValueOnce(['cmd_7', 'cmd_8']);
    await h.open();
    expect(h.showReviews.mock.calls).toEqual([[['cmd_7', 'cmd_8']]]);
    await advance(20_000);
    h.show(running);
    await advance(20_000);
    h.show(ended);
    await advance(20_000);
    expect(h.reviewedAt).toEqual([0, 20_000, 40_000]);
  });

  it('asks nothing more while a message from elsewhere runs', async () => {
    const h = prepare(running);
    await h.open();
    await advance(65_000);
    expect(h.reviewedAt).toEqual([0]);
  });

  it('asks every 30 seconds while a message of this tab runs, together with the list', async () => {
    const h = prepare(running);
    h.worksForUs.mockReturnValue(true);
    await h.open();
    await advance(65_000);
    expect(h.reviewedAt).toEqual([0, 30_000, 60_000]);
    expect(h.readAt).toEqual(expect.arrayContaining(h.reviewedAt));
    h.show(ended);
    await advance(120_000);
    // Once for the end of the reply.
    expect(h.reviewedAt).toEqual([0, 30_000, 60_000, 65_000]);
  });

  it('asks nothing while nobody sees the page, and at once on return if it is due', async () => {
    const h = prepare(running);
    h.worksForUs.mockReturnValue(true);
    await h.open();
    h.watch.permit();
    await advance(60_000);
    expect(h.reviewedAt).toEqual([0]);
    await h.open();
    expect(h.reviewedAt).toEqual([0, 60_000]);
    h.watch.permit();
    await advance(5000);
    await h.open();
    expect(h.reviewedAt).toEqual([0, 60_000]);
    expect(h.readAt).toEqual([0, 60_000, 65_000]);
  });

  it('asks once a minute, and on each return, while only this list can end a look', async () => {
    const h = prepare();
    h.showReviews.mockReturnValue(true);
    h.reviews.mockResolvedValue(['cmd_7']);
    await h.open();
    await advance(120_000);
    expect(h.reviewedAt).toEqual([0, 60_000, 120_000]);
    // A failure does not end it, and brings nothing forward but the two attempts after it.
    h.reviews.mockRejectedValue(new ApiError(403, 'Forbidden'));
    await advance(120_000);
    expect(h.reviewedAt.slice(3)).toEqual([180_000, 240_000]);
    h.reviews.mockResolvedValue(['cmd_7']);
    h.watch.permit();
    await advance(5000);
    await h.open();
    expect(h.reviewedAt.slice(5)).toEqual([245_000]);
    h.showReviews.mockReturnValue(false);
    await advance(600_000);
    expect(h.reviewedAt.slice(6)).toEqual([305_000]);
    h.watch.permit();
    await h.open();
    expect(h.reviewedAt).toHaveLength(7);
  });

  it('says when its request leaves, because a newer status counts more', async () => {
    const h = prepare({}, 50);
    void h.open();
    await advance(49);
    expect(h.reviewsLeave).not.toHaveBeenCalled();
    await advance(1);
    expect(h.reviewsLeave).toHaveBeenCalledOnce();
  });

  it('shares the checks of the account with the list', async () => {
    const h = prepare(running);
    h.worksForUs.mockReturnValue(true);
    const service = harness();
    const session = (await service.client.agentTransport!.open('agt_1'))!;
    const fetch = service.fetch.getMockImplementation()!;
    const none = { object: 'cma.agent.command_reviews', agent_id: 'agt_1', data: [] };
    service.fetch.mockImplementation(async (input, init) =>
      String(input).includes('/command-reviews')
        ? json({ ...none, next_after: null })
        : fetch(input, init),
    );
    h.queue.mockReturnValue(messageQueue(session));
    const checks = () => service.currentUser.mock.calls.length;
    const before = checks();
    await h.open();
    // Both begin with the same check. After its answer each one makes its own.
    expect(checks() - before).toBe(3);
    await advance(29_000);
    const quiet = checks();
    await advance(1000);
    expect(checks() - quiet).toBe(3);
    expect(h.showReviews).toHaveBeenCalledTimes(2);
  });

  it('tries twice more after a failure, shows nothing and leaves the list alone', async () => {
    const h = prepare();
    h.reviews.mockRejectedValue(new TransportError('connection closed'));
    await h.open();
    await advance(60_000);
    expect(h.reviewedAt).toHaveLength(3);
    expect(h.showReviews).not.toHaveBeenCalled();
    expect(h.changed).not.toHaveBeenCalled();
    expect(h.readAt).toEqual([0]);
    h.show(running);
    await advance(29_000);
    expect(h.reviewedAt).toHaveLength(6);
  });

  it('takes a refusal as the answer', async () => {
    const h = prepare();
    h.reviews.mockRejectedValue(new ApiError(404, 'Not found', 'resource_not_found'));
    await h.open();
    await advance(60_000);
    expect(h.reviewedAt).toEqual([0]);
    expect(h.changed).not.toHaveBeenCalled();
  });

  it('waits for the time that the server named', async () => {
    const h = prepare();
    h.reviews.mockRejectedValueOnce(busy(20_000));
    await h.open();
    h.watch.lookAgain();
    h.show(running);
    await advance(19_999);
    expect(h.reviewedAt).toEqual([0]);
    await advance(1);
    expect(h.reviewedAt).toEqual([0, 20_000]);
  });
});
