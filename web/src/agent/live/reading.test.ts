import { ApiError, TransportError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../../data/testing/deferred.test-support';
import { tabStorage } from '../../state/persisted';
import { AGENT_DETAIL } from '../../test/agent';
import { workspaceFixture } from '../../test/hierarchy';
import { agentReadRetryAt } from '../controllerError';
import { conversationFromTranscript } from '../conversation';
import type { ConversationState } from '../model';
import { IdentityChangedError } from '../transport/identity';
import type { Connection, FollowRequest, LoadedPart, LoadRequest, StreamFact } from './connection';
import { LiveAgent } from './LiveAgent';
import { confirmed } from './openLive.fixture';

beforeEach(() => {
  tabStorage().clear();
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  vi.spyOn(console, 'warn').mockImplementation(() => {});
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const advance = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const details = {
  detail: { ...AGENT_DETAIL, firstMessage: undefined },
  workspace: workspaceFixture(),
};
/** A stream can continue from `position`. Text that is shown early does not have one yet. */
const conversation = (text: string, cursor: number, position = true): ConversationState => ({
  ...conversationFromTranscript({ agentId: 'agt_1', turns: [], throughSeq: 0 }),
  cursor,
  agentCursor: position ? `position ${cursor}` : undefined,
  messages: [{ id: text, role: 'user', content: text, sequence: cursor, status: 'complete' }],
});
const loaded = (text: string, cursor = 1, change: Partial<LoadedPart> = {}): LoadedPart => ({
  details,
  history: 'complete',
  change: () => conversation(text, cursor),
  ...change,
});
const early = (text: string, cursor: number): LoadedPart =>
  loaded(text, cursor, {
    history: 'loading',
    change: () => conversation(text, cursor, false),
  });
/** The first part of a load. Nothing of the conversation is there yet. */
const titled = (title: string): LoadedPart => ({
  details: { ...details, detail: { ...details.detail, title } },
  history: 'loading',
});
const busy = (seconds: number) =>
  new ApiError(429, 'Busy', 'rate_limited', undefined, seconds * 1000);

/** A connection that answers with what a test tells it, and an open Agent on it. */
function open(answer?: Connection['answer']) {
  const loads: {
    readonly request: LoadRequest;
    readonly show: (part: LoadedPart) => void;
    readonly answer: ReturnType<typeof deferred<LoadedPart>>;
  }[] = [];
  const streams: {
    readonly request: FollowRequest;
    readonly report: (fact: StreamFact) => void;
    readonly end: () => void;
    readonly fail: (error: unknown) => void;
  }[] = [];
  const load = vi.fn<Connection['load']>(async (request, show) => {
    const answer = deferred<LoadedPart>();
    loads.push({ request, show, answer });
    show(await answer.promise);
  });
  const readDetails = vi.fn<Connection['readDetails']>(async () => details);
  const follow = vi.fn<Connection['follow']>(
    (request, report) =>
      new Promise((end, fail) => {
        request.signal.addEventListener('abort', () => fail(request.signal.reason));
        streams.push({ request, report, end, fail });
      }),
  );
  const readList = vi.fn(async () => []);
  const connect = vi.fn(async () => ({
    connection: {
      canFollow: ({ agentCursor }: ConversationState) => agentCursor !== undefined,
      load,
      readDetails,
      readDetail: vi.fn(),
      follow,
      queue: { list: readList, reviews: async () => [] },
      answer,
    },
    account: {
      user: 'person-1',
      check: async () => {},
      requireCurrent: () => {},
      record: { storage: tabStorage(), key: 'agt_1', epoch: 'sign-in-1' },
      messages: () => ({ find: vi.fn(), submit: vi.fn() }),
    },
  }));
  const live = new LiveAgent('agt_1', { status: 'loading' }, vi.fn(), connect, vi.fn());
  const closeAgent = live.start();
  const closePage = live.write({
    requireAccess: async () => {},
    restore: () => false,
    onRecordUnreadable: () => {},
    onRecordUnsaved: () => {},
  });
  const close = () => {
    closePage();
    closeAgent();
  };
  live.permit(confirmed);
  const state = () => live.snapshot().state;
  const texts = () => {
    const now = state();
    return now.status === 'ready' ? now.conversation.messages.map(({ content }) => content) : now;
  };
  const following = () => streams.filter(({ request }) => !request.signal.aborted);
  return {
    live,
    close,
    loads,
    streams,
    following,
    connect,
    load,
    readDetails,
    follow,
    /** How often the list of the messages that wait was read. */
    lists: () => readList.mock.calls.length,
    state,
    texts,
  };
}

async function opened() {
  const h = open();
  await advance();
  h.loads[0]!.answer.resolve(loaded('First'));
  await advance();
  expect(h.texts()).toEqual(['First']);
  expect(h.streams).toHaveLength(1);
  expect(h.lists()).toBe(1);
  return h;
}

it('keeps the conversation on the screen while it is read again', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  expect(h.texts()).toEqual(['First']);
  expect(h.state()).toMatchObject({ historyLoading: true });
  expect(h.streams[0]!.request.signal.aborted).toBe(true);
  expect(h.loads[1]!.request).toMatchObject({ anew: true });
  h.loads[1]!.answer.resolve(loaded('Second', 7));
  await advance();
  expect(h.texts()).toEqual(['Second']);
  expect(h.state()).toMatchObject({ historyLoading: false, historyUnavailable: false });
  expect(h.streams[1]!.request.from.cursor).toBe(7);
  // What waits can have changed too.
  expect(h.lists()).toBe(2);
  h.close();
});

it('shows what is read again part by part, and the old text until there is new one', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.show(titled('A new title'));
  await advance();
  expect(h.state()).toMatchObject({ detail: { title: 'A new title' }, historyLoading: true });
  expect(h.texts()).toEqual(['First']);
  expect(h.following()).toHaveLength(0);
  expect(h.lists()).toBe(1);
  h.loads[1]!.show(early('Second', 6));
  await advance();
  expect(h.texts()).toEqual(['Second']);
  expect(h.lists()).toBe(2);
  expect(h.following()).toHaveLength(0);
  h.loads[1]!.show(loaded('Second', 7, { history: 'loading' }));
  await advance();
  expect(h.following().map(({ request }) => request.from.cursor)).toEqual([7]);
  h.streams[1]!.report({ type: 'event', change: () => conversation('Second, then more', 8) });
  expect(h.texts()).toEqual(['Second, then more']);
  h.loads[1]!.answer.resolve(loaded('Everything', 8));
  await advance();
  expect(h.state()).toMatchObject({ historyLoading: false });
  expect(h.streams).toHaveLength(2);
  expect(h.lists()).toBe(2);
  h.close();
});

it.each(['complete', 'unavailable'] as const)(
  'tells Stop that the conversation is read again, until that has ended (history: %s)',
  async (end) => {
    const h = await opened();
    const stop = { activeRunId: '1', agentCursor: 'position 1' };
    h.live.update((current) =>
      current.status === 'ready'
        ? { ...current, conversation: { ...current.conversation, ...stop } }
        : current,
    );
    h.live.requestStop({ type: 'pressed', target: h.live.running! })!({
      saved: [{ state: 'accepted' }],
    });
    const waiting = h.live.snapshot().stop;
    expect(waiting).toMatchObject({ phase: 'stopping' });
    const again = { ...waiting, rereading: true };
    h.live.reload();
    await advance();
    expect(h.live.snapshot().stop).toEqual(again);
    h.loads[1]!.answer.reject(busy(10));
    await advance(9999);
    expect(h.live.snapshot().stop).toEqual(again);
    await advance(1);
    const next = h.loads[2]!;
    const text = { change: () => ({ ...conversation('Second', 7), ...stop }) };
    next.show(loaded('Second', 7, { ...text, history: 'loading' }));
    expect(h.live.snapshot().stop).toEqual(again);
    next.answer.resolve(loaded('Second', 7, { ...text, history: end }));
    await advance();
    expect(h.live.snapshot().stop).toBe(waiting);
    h.close();
  },
);

/** The position is known, but the text is not there yet, or could not be read. */
const withoutText = (cursor: number, history: LoadedPart['history']): LoadedPart =>
  loaded('', cursor, { history, change: () => ({ ...conversation('', cursor), messages: [] }) });

it('keeps the text while only the position of the new one is there', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.show(withoutText(7, 'loading'));
  await advance();
  expect(h.texts()).toEqual(['First']);
  expect(h.following()).toHaveLength(0);
  expect(h.lists()).toBe(1);
  h.loads[1]!.show(loaded('Second', 7, { history: 'loading' }));
  await advance();
  expect(h.texts()).toEqual(['Second']);
  expect(h.following().map(({ request }) => request.from.cursor)).toEqual([7]);
  h.close();
});

it('keeps the text, with its stream, when nothing of the new one could be read', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.answer.resolve(withoutText(7, 'unavailable'));
  await advance();
  expect(h.texts()).toEqual(['First']);
  expect(h.state()).toMatchObject({ historyLoading: false, historyUnavailable: true });
  expect(h.following().map(({ request }) => request.from.cursor)).toEqual([1]);
  expect(h.lists()).toBe(1);
  await advance(5000);
  h.loads[2]!.answer.resolve(loaded('Second', 7));
  await advance();
  expect(h.texts()).toEqual(['Second']);
  expect(h.lists()).toBeGreaterThan(1);
  h.close();
});

it('takes the text away when the whole history says that there is none', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.answer.resolve(withoutText(7, 'complete'));
  await advance();
  expect(h.texts()).toEqual([]);
  h.close();
});

it('follows only while the conversation has a position, also after a return', async () => {
  const h = open();
  await advance();
  h.loads[0]!.show(loaded('First', 5, { history: 'loading' }));
  await advance();
  expect(h.following()).toHaveLength(1);
  h.live.permit(undefined);
  await advance(1000);
  h.live.permit(confirmed);
  await advance();
  expect(h.load).toHaveBeenCalledTimes(2);
  expect(h.texts()).toEqual(['First']);
  h.loads[1]!.show(early('First and second', 6));
  await advance();
  expect(h.following()).toHaveLength(0);
  h.loads[1]!.show(loaded('First and second', 7, { history: 'loading' }));
  await advance();
  expect(h.following().map(({ request }) => request.from.cursor)).toEqual([7]);
  h.close();
});

it('keeps it, with its stream, when reading it again fails for a while', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.answer.reject(new TransportError('connection lost'));
  await advance();
  expect(h.texts()).toEqual(['First']);
  expect(h.state()).toMatchObject({ historyLoading: false, historyUnavailable: true });
  expect(h.streams).toHaveLength(2);
  h.streams[1]!.report({ type: 'event', change: () => conversation('First, then more', 2) });
  expect(h.texts()).toEqual(['First, then more']);
  h.close();
});

it('reads what waits again when an attempt has succeeded, and not before', async () => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.answer.reject(new TransportError('connection lost'));
  await advance();
  expect(h.lists()).toBe(1);
  await advance(10_000);
  h.loads[2]!.answer.resolve(loaded('Second', 7));
  await advance();
  const read = h.lists();
  expect(read).toBeGreaterThan(1);
  h.live.refreshDetails();
  await advance(60_000);
  expect(h.lists()).toBe(read);
  h.close();
});

it('keeps the reason and the waiting time when a part of a failed load arrives late', async () => {
  const h = open();
  h.load.mockImplementationOnce(async (_, show) => {
    const late = async () => {
      for (let part = 0; part < 8; part += 1) {
        await Promise.resolve();
        show(loaded('Late', 1, { history: 'loading' }));
      }
    };
    late().catch(() => {});
    throw busy(20);
  });
  await advance();
  expect(agentReadRetryAt(h.state())).toBe(Date.now() + 20_000);
  h.live.reload();
  await advance(19_999);
  expect(h.load).toHaveBeenCalledOnce();
  await advance(1);
  expect(h.load).toHaveBeenCalledTimes(2);
  h.close();
});

it('asks for the details of a restarted Agent until they are there, beside a repair that fails', async () => {
  const h = await opened();
  const failure = new ApiError(503, 'Unavailable', 'unavailable');
  h.load.mockRejectedValue(failure);
  h.readDetails.mockRejectedValue(failure);
  h.live.restarted();
  await advance(60_000);
  expect(h.state()).toMatchObject({ restarting: true, historyUnavailable: true });
  h.readDetails.mockResolvedValue(details);
  await advance(30_000);
  expect(h.state()).toMatchObject({ restarting: false, historyUnavailable: true });
  h.readDetails.mockClear();
  await advance(120_000);
  expect(h.readDetails).not.toHaveBeenCalled();
  h.close();
});

it('asks for the details of a restarted Agent again after the time that the server named', async () => {
  const h = await opened();
  h.readDetails.mockRejectedValue(busy(20));
  h.live.refreshDetails();
  await advance(1000);
  h.live.restarted();
  await advance(18_999);
  expect(h.readDetails).toHaveBeenCalledOnce();
  await advance(1);
  expect(h.readDetails).toHaveBeenCalledTimes(2);
  expect(h.state()).toMatchObject({ restarting: true });
  h.readDetails.mockResolvedValue(details);
  await advance(20_000);
  expect(h.readDetails).toHaveBeenCalledTimes(3);
  expect(h.state()).toMatchObject({ restarting: false });
  h.close();
});

it.each([
  ['access is refused', new ApiError(403, 'Forbidden', 'forbidden')],
  ['the account has changed', new IdentityChangedError()],
])('takes it away when %s', async (_, refusal) => {
  const h = await opened();
  h.live.reload();
  await advance();
  h.loads[1]!.answer.reject(refusal);
  await advance();
  expect(h.state()).toMatchObject({ status: 'error' });
  await advance(60_000);
  expect(h.load).toHaveBeenCalledTimes(2);
  expect(h.streams).toHaveLength(1);
  h.close();
});

it.each([
  ['access is refused', new ApiError(403, 'Forbidden', 'forbidden')],
  ['the Agent is not there', new ApiError(404, 'Not found', 'agent_not_found')],
  ['the account has changed', new IdentityChangedError()],
])('tries once more when a person comes back after %s', async (_, refusal) => {
  const h = open();
  await advance();
  h.loads[0]!.answer.reject(refusal);
  await advance(60_000);
  expect(h.state()).toMatchObject({ status: 'error' });
  expect(h.load).toHaveBeenCalledOnce();
  h.live.permit({ ...confirmed, checking: true });
  h.live.permit(confirmed);
  await advance();
  expect(h.load).toHaveBeenCalledOnce();
  h.live.permit(undefined);
  h.live.permit(confirmed);
  await advance();
  expect(h.load).toHaveBeenCalledTimes(2);
  h.loads[1]!.answer.resolve(loaded('First'));
  await advance();
  expect(h.texts()).toEqual(['First']);
  h.close();
});

it.each([403, 404])('starts from nothing when the details are refused with %i', async (status) => {
  const h = await opened();
  h.readDetails.mockRejectedValueOnce(new ApiError(status, 'Refused', 'refused'));
  h.live.refreshDetails();
  await advance();
  expect(h.state()).toEqual({ status: 'loading' });
  h.loads[1]!.answer.reject(new ApiError(503, 'Unavailable', 'unavailable'));
  await advance();
  expect(h.state()).toMatchObject({ status: 'error' });
  expect(h.following()).toHaveLength(0);
  h.close();
});

it('says why nothing is shown when the details are refused while a repair waits', async () => {
  const h = open();
  await advance();
  h.loads[0]!.answer.resolve(loaded('First', 1, { history: 'unavailable', failure: busy(20) }));
  await advance(1000);
  h.readDetails.mockRejectedValueOnce(new ApiError(403, 'Refused', 'refused'));
  h.live.refreshDetails();
  await advance();
  expect(h.state()).toEqual({
    status: 'error',
    message: 'Agent is busy. Retrying automatically.',
    retryAt: Date.now() + 19_000,
  });
  await advance(18_999);
  expect(h.load).toHaveBeenCalledOnce();
  await advance(1);
  h.loads[1]!.answer.resolve(loaded('First'));
  await advance();
  expect(h.texts()).toEqual(['First']);
  h.close();
});

it.each([
  ['at the time that the server named for the details', busy(20), 19_000],
  ['at once if the server named none', new TransportError('connection lost'), 0],
])('opens the Agent again %s', async (_, failure, left) => {
  const h = await opened();
  h.readDetails.mockRejectedValueOnce(failure);
  h.live.refreshDetails();
  await advance(1000);
  h.close();
  const close = h.live.start();
  h.live.permit(confirmed);
  await advance(Math.max(0, left - 1));
  expect(h.readDetails).toHaveBeenCalledTimes(left ? 1 : 2);
  await advance(1);
  expect(h.readDetails).toHaveBeenCalledTimes(2);
  close();
});

it('leaves the conversation as it is while the server named a time for the details', async () => {
  const h = await opened();
  h.readDetails.mockRejectedValueOnce(busy(20));
  h.live.refreshDetails();
  await advance();
  expect(h.live.reload()).toBe(false);
  expect(h.state()).toMatchObject({ historyLoading: false });
  expect(h.following()).toHaveLength(1);
  await advance(20_000);
  expect(h.live.reload()).toBe(true);
  h.close();
});

it('waits as long as the server named before it repairs the history, also for a person', async () => {
  const h = open();
  await advance();
  h.loads[0]!.answer.resolve(loaded('First', 1, { history: 'unavailable', failure: busy(20) }));
  await advance();
  h.live.reload();
  h.live.permit(undefined);
  await advance(10_000);
  h.live.permit(confirmed);
  h.live.reload();
  await advance(9999);
  expect(h.load).toHaveBeenCalledOnce();
  await advance(1);
  expect(h.load).toHaveBeenCalledTimes(2);
  expect(h.loads[1]!.request).toMatchObject({ anew: false });
  h.loads[1]!.answer.resolve(loaded('First'));
  await advance();
  expect(h.state()).toMatchObject({ historyUnavailable: false });
  h.close();
});

it('lets the waiting time of a repair go on while another Agent is open', async () => {
  const h = open();
  await advance();
  h.loads[0]!.answer.resolve(loaded('First', 1, { history: 'unavailable' }));
  await advance(1000);
  h.close();
  await advance(3000);
  const close = h.live.start();
  h.live.permit(confirmed);
  await advance(999);
  expect(h.load).toHaveBeenCalledOnce();
  await advance(1);
  expect(h.load).toHaveBeenCalledTimes(2);
  close();
});

it('reads a history with a gap at once for a person if the server named no time', async () => {
  const h = open();
  await advance();
  h.loads[0]!.answer.resolve(
    loaded('First', 1, { history: 'unavailable', failure: new TransportError('lost') }),
  );
  await advance(1000);
  h.live.reload();
  await advance();
  expect(h.load).toHaveBeenCalledTimes(2);
  h.close();
});

it('looks at the details only, and follows from its place, when it is opened again', async () => {
  const h = await opened();
  h.streams[0]!.report({ type: 'event', change: () => conversation('First', 5) });
  h.close();
  expect(h.streams[0]!.request.signal.aborted).toBe(true);
  const close = h.live.start();
  h.live.permit(confirmed);
  await advance();
  expect(h.connect).toHaveBeenCalledOnce();
  expect(h.load).toHaveBeenCalledOnce();
  expect(h.readDetails).toHaveBeenCalledOnce();
  expect(h.streams[1]!.request.from.cursor).toBe(5);
  close();
});

it('reads nothing again when the same access is confirmed once more', async () => {
  const h = await opened();
  h.live.permit(undefined);
  await advance(60_000);
  expect(h.live.snapshot().stream.state).toBe('off');
  h.live.permit({ epoch: confirmed.epoch });
  await advance();
  expect(h.readDetails).not.toHaveBeenCalled();
  expect(h.load).toHaveBeenCalledOnce();
  expect(h.streams).toHaveLength(2);
  // Other rights: nothing goes on that was started before.
  h.live.permit({ epoch: confirmed.epoch + 1 });
  await advance();
  expect(h.readDetails).toHaveBeenCalledOnce();
  expect(h.streams[1]!.request.signal.aborted).toBe(true);
  expect(h.streams).toHaveLength(3);
  h.close();
});

it('keeps the stream while the page checks the account again, and reads nothing else', async () => {
  const h = await opened();
  h.live.permit({ ...confirmed, checking: true });
  h.live.refreshDetails();
  await advance(1000);
  expect(h.streams).toHaveLength(1);
  expect(h.streams[0]!.request.signal.aborted).toBe(false);
  expect(h.readDetails).not.toHaveBeenCalled();
  await expect(h.live.catchUp(new AbortController().signal)).rejects.toThrow('cannot be read now');
  h.live.permit(confirmed);
  await advance();
  expect(h.readDetails).toHaveBeenCalledOnce();
  expect(h.streams).toHaveLength(1);
  h.close();
});

it('reads the details again when the page names another place, and fails closed', async () => {
  const h = await opened();
  const place = { workspaceId: 'wsp_2', sandboxId: 'sbx_2' };
  h.readDetails.mockRejectedValueOnce(new Error('Agent projections changed identity.'));
  h.live.permit({ ...confirmed, place });
  await advance();
  expect(h.readDetails.mock.calls[0]![0]).toEqual(place);
  expect(h.state()).toMatchObject({ status: 'error' });
  h.live.permit({ ...confirmed, place: { ...place } });
  await advance();
  expect(h.readDetails).toHaveBeenCalledOnce();
  h.close();
});

it('starts a refused stream again after the conversation was read again', async () => {
  const h = await opened();
  const refusal = new ApiError(409, 'Changed', 'stream_changed');
  h.streams[0]!.fail(refusal);
  await advance(60_000);
  expect(h.live.snapshot().stream).toEqual({ state: 'ended', refusal });
  expect(h.streams).toHaveLength(1);
  h.live.reload();
  await advance();
  h.loads[1]!.answer.resolve(loaded('Second', 2));
  await advance();
  expect(h.streams).toHaveLength(2);
  expect(h.live.snapshot().stream.state).toBe('off');
  h.close();
});

it('catches up beside the open stream, from the place it has, and fails without one', async () => {
  const h = open();
  const signal = new AbortController().signal;
  await expect(h.live.catchUp(signal)).rejects.toThrow('not complete');
  await advance();
  h.loads[0]!.answer.resolve(loaded('First', 3));
  await advance();
  const caughtUp = h.live.catchUp(signal);
  expect(h.streams[1]!.request).toMatchObject({ once: true, from: { cursor: 3 } });
  expect(h.streams[0]!.request.signal.aborted).toBe(false);
  h.streams[1]!.report({ type: 'event', change: () => conversation('First and second', 4) });
  h.streams[1]!.end();
  await caughtUp;
  expect(h.texts()).toEqual(['First and second']);
  h.live.reload();
  await expect(h.live.catchUp(signal)).rejects.toThrow('not complete');
  h.close();
});

it('reads the answer to a message in place of the stream, until it ends or the access does', async () => {
  const h = open((_from, report) => ({ delta }) => {
    if (typeof delta === 'string') report({ type: 'event', change: () => conversation(delta, 9) });
  });
  await advance();
  h.loads[0]!.answer.resolve(loaded('First'));
  await advance();
  expect(h.following()).toHaveLength(1);
  const says = (delta: string) => {
    return { type: 'TEXT_MESSAGE_CONTENT', threadId: 'agt_1', runId: '1', messageId: 'm', delta };
  };
  const first = h.live.answer()!;
  await advance();
  expect(h.following()).toHaveLength(0);
  first.read(says('Its answer'));
  expect(h.texts()).toEqual(['Its answer']);
  first.end();
  await advance();
  expect(h.following()).toHaveLength(1);

  const second = h.live.answer()!;
  h.live.permit(undefined);
  expect(second.signal.aborted).toBe(true);
  second.read(says('Too late'));
  expect(h.texts()).toEqual(['Its answer']);
  // Nobody ends the second one, and the stream does not wait for that.
  h.live.permit(confirmed);
  await advance(5000);
  expect(h.following()).toHaveLength(1);
  h.close();
});

it('ends what a failed load has left behind, and nothing after one that has succeeded', async () => {
  const { loads, close } = open();
  await advance();
  loads[0]!.answer.reject(new TransportError('The connection is lost.'));
  await advance();
  expect(loads[0]!.request.signal.aborted).toBe(true);
  await advance(60_000);
  expect(loads).toHaveLength(2);
  loads[1]!.answer.resolve(loaded('First question'));
  await advance();
  expect(loads[1]!.request.signal.aborted).toBe(false);
  close();
});
