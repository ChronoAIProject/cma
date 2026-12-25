import { ApiError, TimeoutError, type V2CommandStatus } from '@cma/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { deferred } from '../../data/testing/deferred.test-support';
import { conversationFromTranscript } from '../conversation';
import {
  composer,
  messageView,
  noInput,
  savedInput,
  type OwnMessage,
  type QueueRow,
  type SavedInput,
} from './input';
import { InputStore } from './InputStore';
import { AgentMessages, type MessageList } from './messages';

beforeEach(() => void vi.useFakeTimers({ now: Date.UTC(2026, 8, 1) }));
afterEach(() => void vi.useRealTimers());
const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

const listed = { commandId: 'cmd-9', responseId: 'resp-9', revision: 4, text: 'Later' };

function open({
  saved = noInput,
  withList = true,
}: { saved?: SavedInput; withList?: boolean } = {}) {
  const store = new InputStore(
    { read: () => savedInput({ ...noInput, ...saved }), write: () => {} },
    () => 'sign-in-1',
    () => false,
  );
  const check = async () => {};
  const submit = vi.fn(async ({ id }: OwnMessage) => ({ commandId: `cmd-${id}` }));
  const find = vi.fn<(message: OwnMessage) => Promise<string | undefined>>();
  const status = vi.fn(async () => ({ status: 'queued', turn_sequence: null }) as V2CommandStatus);
  const servers = {
    input: { check, submit, find },
    questions: { check, status, readable: async () => true },
  };
  const change = vi.fn<MessageList['server']['change']>().mockResolvedValue(5);
  const refresh = vi.fn();
  const lookAgain = vi.fn();
  const conversation = conversationFromTranscript({ agentId: 'agt_1', turns: [], throughSeq: 0 });
  const messages = new AgentMessages(
    store,
    servers,
    servers,
    async () => conversation,
    withList ? { server: { check, change }, refresh, lookAgain, hold: vi.fn() } : undefined,
  );
  messages.permit(true);
  const mocks = { submit, find, status, change, refresh, lookAgain };
  /** The text comes into the conversation, and the row names no command. */
  const shows = (sequence: number, content: string) => {
    const row = { id: `event-${String(sequence)}`, role: 'user', status: 'complete' } as const;
    const shown = [{ ...row, sequence, content }];
    messages.showConversation({ ...conversation, messages: shown, cursor: sequence });
  };
  return { messages, store, shows, ...mocks, input: () => store.state() };
}

describe('a press', () => {
  it('is taken once, with its kind of request', async () => {
    const page = open();
    const request = { kind: 'interrupt', responseId: 'resp-1', turn: 3, revision: 7 } as const;
    expect(page.messages.send('Do this', request)).toBe(true);
    expect(page.messages.send('And this')).toBe(false);
    await settle();
    expect(page.submit).toHaveBeenCalledOnce();
    expect(page.submit.mock.calls[0]![0]).toMatchObject({ text: 'Do this', request });
    expect(page.messages.send('And this')).toBe(true);
  });

  it('is not taken while the page may not send', async () => {
    const page = open();
    page.messages.block('sandbox');
    expect(page.messages.send('Hello')).toBe(false);
    await settle();
    expect(page.submit).not.toHaveBeenCalled();
    expect(page.input().messages).toEqual([]);
  });

  it('on a suggested answer does not use what is in the message box', async () => {
    const refused: OwnMessage = {
      id: 'key-1',
      text: 'Hello',
      request: { kind: 'message' },
      delivery: { phase: 'refused' },
    };
    const page = open({ saved: { ...noInput, messages: [refused], inBox: 'key-1' } });
    const answer = { turn_sequence: 3, answer_sequence: 5 };
    expect(page.messages.send('Yes', { kind: 'answer', answer })).toBe(true);
    await settle();
    expect(page.input().inBox).toBe('key-1');
    expect(page.messages.send('Hello')).toBe(true);
    expect(page.input().messages.map(({ id }) => id)).not.toContain('key-1');
  });
});

describe('a page with the list of what waits', () => {
  it('reads it again after the server has taken something, and asks nothing before', async () => {
    const page = open();
    page.messages.showList([listed]);
    page.messages.send('Hello');
    await settle();
    expect(page.refresh).toHaveBeenCalledTimes(1);
    await page.messages.change('cmd-9', { text: 'Earlier' });
    expect(page.refresh).toHaveBeenCalledTimes(2);
    expect(page.change.mock.calls).toMatchObject([[{ commandId: 'cmd-9', text: 'Earlier' }]]);
    expect(page.status).not.toHaveBeenCalled();
    // The new message is not in the list, so it has to be asked about.
    page.messages.showList([{ ...listed, revision: 5, text: 'Earlier' }]);
    await settle();
    expect(page.status).toHaveBeenCalledOnce();
  });

  it('reads the list too when a person asks about a message', async () => {
    const page = open();
    page.messages.send('Hello');
    await settle();
    page.messages.showList([]);
    await settle();
    const { id, delivery } = page.input().messages[0]!;
    const commandId = delivery.phase === 'accepted' ? delivery.commandId : '';
    page.messages.showReviews([commandId]);
    page.status.mockClear();
    expect(page.lookAgain).not.toHaveBeenCalled();
    await page.messages.act(id, 'status');
    expect(page.lookAgain).toHaveBeenCalledOnce();
    expect(page.status).toHaveBeenCalledOnce();
  });

  it('repeats or puts away an edit without an answer', async () => {
    const page = open();
    page.messages.showList([listed]);
    page.change.mockRejectedValueOnce(new TypeError('offline'));
    await page.messages.change('cmd-9', { text: 'Earlier' });
    await page.messages.repeatChange(page.input().changes[0]!.key);
    expect(page.input().changes).toEqual([]);
    page.change.mockRejectedValueOnce(new TypeError('offline'));
    await page.messages.change('cmd-9');
    page.messages.discardChange(page.input().changes[0]!.key);
    expect(page.input().changes).toEqual([]);
    expect(page.change).toHaveBeenCalledTimes(3);
  });
});

describe('a message without an answer', () => {
  const offline = new TypeError('Failed to fetch');
  const listsAskAbout = async (page: ReturnType<typeof open>, rows: readonly QueueRow[] = []) => {
    page.find.mockClear();
    page.messages.showList(rows);
    await settle(60_000);
    return page.find.mock.calls.length;
  };
  /** The text is in the conversation before the request has failed, and nobody hears the question. */
  const failsAfterItsText = async (page: ReturnType<typeof open>, press: () => unknown) => {
    const sending = deferred<{ commandId: string }>();
    page.submit.mockReturnValueOnce(sending.promise);
    void press();
    await settle();
    page.shows(11, 'Hello');
    page.find.mockRejectedValue(offline);
    sending.reject(offline);
    await settle();
  };

  it('is asked about with every list if its text came while the request was under way', async () => {
    const page = open();
    await failsAfterItsText(page, () => page.messages.send('Hello'));
    expect(await listsAskAbout(page)).toBe(1);
    expect(await listsAskAbout(page)).toBe(1);
    page.find.mockResolvedValue(undefined);
    expect(await listsAskAbout(page)).toBe(1);
    // An answer is an answer, also if the server does not know the key.
    expect(await listsAskAbout(page)).toBe(0);
    // The message could be this row from elsewhere. The answer notes that it is not.
    const twin = [{ ...listed, text: 'Hello' }];
    expect(await listsAskAbout(page, twin)).toBe(1);
    expect(await listsAskAbout(page, twin)).toBe(0);
    expect(await listsAskAbout(page, twin)).toBe(0);
  });

  it('is asked about again after it was sent once more, whatever the server said before', async () => {
    const page = open();
    page.submit.mockRejectedValueOnce(offline);
    page.find.mockResolvedValue(undefined);
    page.messages.send('Hello');
    await settle();
    page.messages.permit(false);
    page.messages.permit(true);
    await settle();
    const { id } = page.input().messages[0]!;
    await failsAfterItsText(page, () => page.messages.act(id, 'asked'));
    expect(page.submit).toHaveBeenCalledTimes(2);
    expect(await listsAskAbout(page)).toBe(1);
    expect(await listsAskAbout(page)).toBe(1);
  });

  it('is asked about when more of the conversation comes, if the page has no list', async () => {
    const page = open({ withList: false });
    await failsAfterItsText(page, () => page.messages.send('Hello'));
    const showsMore = async (sequence: number) => {
      page.find.mockClear();
      page.shows(sequence, 'Something else');
      await settle(60_000);
      return page.find.mock.calls.length;
    };
    expect(await showsMore(14)).toBe(1);
    expect(await showsMore(17)).toBe(1);
    page.find.mockResolvedValue(undefined);
    expect(await showsMore(20)).toBe(1);
    expect(await showsMore(23)).toBe(0);
  });

  describe.each([
    ['without a list', false],
    ['with a list', true],
  ])('%s, while the status of another one names a turn,', (_, withList) => {
    it.each([
      ...[401, 403, 404, 500, 502, 504].map(
        (status) => new ApiError(status, `Status ${String(status)}`),
      ),
      offline,
      new TimeoutError(5_000),
    ])('is asked about once until there is news: %s', async (failure) => {
      const from = { signIn: 'sign-in-1', after: 10 };
      const request = { kind: 'message' } as const;
      const messages: OwnMessage[] = [
        { id: 'key-1', text: 'Hello', request, from, delivery: { phase: 'unconfirmed' } },
        {
          id: 'key-2',
          text: 'And this',
          request,
          from,
          delivery: { phase: 'accepted', commandId: 'cmd-2' },
        },
      ];
      const page = open({ saved: { ...noInput, messages }, withList });
      page.status.mockResolvedValue({
        status: 'in_progress',
        turn_sequence: 21,
        receipt: { command_id: 'cmd-2' },
      } as V2CommandStatus);
      page.find.mockImplementation(async () => {
        await new Promise((answer) => setTimeout(answer, 200));
        throw failure;
      });
      if (withList) page.messages.showList([]);
      await settle(1000);
      const askedAfter = async (news: () => void) => {
        page.find.mockClear();
        news();
        await settle(60_000);
        return page.find.mock.calls.length;
      };
      expect(await askedAfter(() => page.shows(11, 'Hello'))).toBe(1);
      const news = withList
        ? () => page.messages.showList([])
        : () => page.shows(14, 'Something else');
      expect(await askedAfter(news)).toBe(1);
      expect(page.status.mock.calls.length).toBeGreaterThan(3);
    });
  });

  const busy = (ms: number) =>
    new ApiError(503, 'Unavailable', 'response_unavailable', undefined, ms);

  it.each([
    ['the request', true, 0],
    ['the question about it', false, 1],
  ])('is asked about after the time that the answer to %s has named', async (_, first, before) => {
    const page = open();
    page.submit.mockRejectedValueOnce(first ? busy(40_000) : offline);
    if (!first) page.find.mockRejectedValueOnce(busy(40_000));
    page.messages.send('Hello');
    await settle(39_999);
    expect(page.find).toHaveBeenCalledTimes(before);
    page.find.mockResolvedValue('cmd-1');
    await settle(1);
    expect(page.find).toHaveBeenCalledTimes(before + 1);
    expect(page.input().messages).toMatchObject([{ delivery: { commandId: 'cmd-1' } }]);
  });

  describe('while every answer to a question of the page names one second', () => {
    const lost: OwnMessage = {
      id: 'key-1',
      text: 'Hello',
      request: { kind: 'message' },
      from: { signIn: 'sign-in-1', after: 10 },
      delivery: { phase: 'unconfirmed', reason: 'CMA did not answer.' },
    };
    const twin = { ...listed, text: 'Hello' };
    beforeEach(() => void vi.spyOn(Math, 'random').mockReturnValue(0));
    afterEach(() => void vi.restoreAllMocks());

    /** Opens the page and gives the seconds of the questions, and all that a person has seen. */
    const watched = () => {
      const page = open({ saved: { ...noInput, messages: [lost] } });
      const start = Date.now();
      const asked: number[] = [];
      const seen = new Set<string>();
      page.find.mockImplementation(async () => {
        asked.push((Date.now() - start) / 1000);
        throw busy(1000);
      });
      const look = () => {
        const { canSend } = composer(page.input(), Date.now());
        const [message] = page.input().messages;
        const { status, text } = messageView(page.input(), message!, Date.now());
        seen.add(JSON.stringify({ canSend, status, text }));
      };
      page.store.subscribe(look);
      look();
      return { ...page, asked, seen, look };
    };

    it('is asked about after growing pauses, and nothing changes on the screen', async () => {
      const page = watched();
      for (let second = 0; second < 600; second += 1) {
        // What the page reads meanwhile brings no question forward.
        if (second % 3 === 0) page.messages.showList([twin]);
        await settle(1000);
        page.look();
      }
      expect(page.asked.slice(0, 8)).toEqual([0, 1, 3, 7, 15, 31, 61, 91]);
      expect(page.asked).toHaveLength(24);
      const text = expect.stringMatching(/^CMA did not answer\./);
      expect([...page.seen].map((view) => JSON.parse(view))).toEqual([
        { canSend: true, status: 'Awaiting confirmation', text },
      ]);
    });

    it('is settled by the first answer, and the next one starts with the short pause', async () => {
      const page = watched();
      await settle(3000);
      expect(page.asked).toEqual([0, 1, 3]);
      page.find.mockResolvedValueOnce('cmd-1');
      await settle(4000);
      expect(page.input().messages).toMatchObject([{ delivery: { commandId: 'cmd-1' } }]);
      page.submit.mockRejectedValueOnce(busy(1000));
      page.messages.send('And this');
      page.asked.length = 0;
      await settle(8000);
      // At 7 the request, whose answer holds the question for a second.
      expect(page.asked).toEqual([8, 9, 11, 15]);
    });

    it('takes a press at any time', async () => {
      const page = watched();
      await settle(3500);
      expect(page.messages.send('And this')).toBe(true);
      await settle();
      page.find.mockResolvedValue(undefined);
      await page.messages.act('key-1', 'asked');
      expect(page.submit.mock.calls.map(([{ text }]) => text)).toEqual(['And this', 'Hello']);
      const phases = page.input().messages.map(({ delivery }) => delivery.phase);
      expect(phases).toEqual(['accepted', 'accepted']);
    });
  });
});

it('asks about an accepted message at once if the page has no list', async () => {
  const page = open({ withList: false });
  page.messages.send('Hello');
  await settle();
  expect(page.status).toHaveBeenCalledOnce();
  expect(page.messages.change('cmd-9')).toBeUndefined();
});
