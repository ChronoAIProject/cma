import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createReadRuntime } from '../../data/readRuntime';
import type { Connection, History, LoadedPart, StreamFact } from '../live/connection';
import {
  readService,
  refuse,
  STARTED_AT,
  VIEWER,
  type ReadService,
} from '../live/readService.fixture';
import type { ConversationState } from '../model';
import { conversationFromTranscript } from '../conversation';
import { connect } from './connect';
import { json } from './controller.fixture';
import { IdentityChangedError, isIdentityChanged } from './identity';

const AGENT = 'agt_1';
const place = { workspaceId: 'wsp_1', sandboxId: 'sbx_1' };
const blank = conversationFromTranscript({ agentId: AGENT, turns: [], throughSeq: 0 });

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers({ now: STARTED_AT });
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** What holds the conversation: it applies every change at once, in the order of arrival. */
class Holder {
  conversation: ConversationState = blank;
  history: History = 'loading';
  readonly seen: string[] = [];

  constructor(private readonly connection: Connection) {}

  show = (part: LoadedPart) => {
    this.conversation = part.change?.(this.conversation, this.history) ?? this.conversation;
    this.history = part.history;
    const streamable = this.connection.canFollow(this.conversation, this.history);
    this.seen.push(
      `${part.history}${streamable ? ', streamable' : ''}: ${this.texts().join(' | ')}`,
    );
  };
  report = (fact: StreamFact) => {
    if (fact.change) this.conversation = fact.change(this.conversation, this.history);
    if (fact.type === 'accepted') this.seen.push('accepted');
  };
  texts = () => this.conversation.messages.map(({ content }) => content);
}

const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

/** The error of a request, or `ended`, once it is over. */
function outcome(request: Promise<void>) {
  const result: { end?: unknown } = {};
  request.then(
    () => (result.end = 'ended'),
    (error: unknown) => (result.end = error),
  );
  return result;
}

async function open(protocol: 'v2' | 'v1', prepare?: (service: ReadService) => void) {
  const service = readService(protocol);
  service.turn(AGENT, 'First question', 'First answer');
  prepare?.(service);
  const client = service.connect();
  const visit = new AbortController();
  const connecting = connect(client, createReadRuntime(), AGENT, visit.signal, {
    user: VIEWER,
    place,
  });
  await settle(100);
  const { connection, account } = await connecting;
  const holder = new Holder(connection);
  const begin = (anew = true) =>
    outcome(connection.load({ signal: visit.signal, place, anew }, holder.show));
  const load = async (anew = true) => {
    const loading = begin(anew);
    await settle(500);
    return loading.end;
  };
  const follow = (request: Partial<Parameters<Connection['follow']>[0]> = {}) =>
    outcome(
      connection.follow(
        { signal: visit.signal, from: holder.conversation, ...request },
        holder.report,
      ),
    );
  return { service, connection, account, holder, begin, load, follow, visit };
}

describe.each(['v2', 'v1'] as const)('a connection, protocol %s', (protocol) => {
  const events = protocol === 'v2' ? 'events' : 'old events';
  const pageOf = ({ log }: ReadService) =>
    protocol === 'v2' ? log(AGENT).page(200) : log(AGENT).oldPage(200, 0);

  it('shows each part once it is there and ends with the complete history', async () => {
    const h = await open(protocol);
    const history = h.service.hold(events);
    const loading = h.begin();
    await settle(100);
    expect(h.holder.seen.at(0)).toBe('loading: ');
    expect(h.holder.seen.at(-1)).toBe('loading, streamable: First question | First answer');
    history(json(pageOf(h.service)));
    await settle(100);
    expect(loading.end).toBe('ended');
    expect(h.holder.seen.at(-1)).toBe('complete, streamable: First question | First answer');
  });

  it('shows only the end if it completes what is held, and fails if the history has a gap', async () => {
    const h = await open(protocol);
    h.service.next(events, refuse(503, 'unavailable'));
    expect(await h.load(false)).toMatchObject({ status: 503 });
    expect(h.holder.seen).toEqual([]);
    expect(await h.load(false)).toBe('ended');
    expect(h.holder.seen).toEqual(['complete, streamable: First question | First answer']);
  });

  it('ends with the messages alone if the history has a gap', async () => {
    const h = await open(protocol);
    const history = h.service.hold(events);
    const loading = h.begin();
    await settle(100);
    history(refuse(503, 'unavailable'));
    await settle(100);
    expect(loading.end).toBe('ended');
    expect(h.holder.history).toBe('unavailable');
    expect(h.holder.texts()).toEqual(['First question', 'First answer']);
    // The stream goes on from the place that an earlier part has named.
    const stream = h.follow();
    await settle(100);
    expect(stream.end).toBeUndefined();
    expect(h.service.entries.at(-1)!.text).toMatch(/stream after 4$/);
  });

  it('keeps what the stream brought while the history was loading', async () => {
    const h = await open(protocol);
    const history = h.service.hold(events);
    const page = pageOf(h.service);
    h.begin();
    await settle(100);
    h.follow();
    await settle(100);
    h.service.turn(AGENT, 'Second question', 'Second answer');
    await settle();
    const texts = ['First question', 'First answer', 'Second question', 'Second answer'];
    expect(h.holder.texts()).toEqual(texts);
    history(json(page));
    await settle(100);
    expect(h.holder.history).toBe('complete');
    expect(h.holder.texts()).toEqual(texts);
  });

  it('adds a later load to a complete conversation without taking anything back', async () => {
    const h = await open(protocol);
    await h.load();
    const older = pageOf(h.service);
    h.follow();
    await settle(100);
    h.service.turn(AGENT, 'Second question', 'Second answer');
    await settle();
    h.service.next(events, json(older));
    h.service.next('transcript', json({ agent_id: AGENT, through_seq: 0, turns: [] }));
    await h.load(false);
    expect(h.holder.texts()).toContain('Second answer');
  });

  it('follows one stream, reports that it was accepted, and does not connect again', async () => {
    const h = await open(protocol);
    await h.load();
    h.holder.seen.length = 0;
    h.service.entries.length = 0;
    const stream = h.follow();
    await settle(100);
    expect(h.holder.seen).toEqual(['accepted']);
    h.service.turn(AGENT, 'Second question', 'Second answer');
    await settle();
    expect(h.holder.texts().slice(2)).toEqual(['Second question', 'Second answer']);
    expect(stream.end).toBeUndefined();
    h.service.endStreams();
    await settle(60_000);
    // The older client reports the ordinary end as a failed read. Both mean: connect again.
    expect(stream.end).toEqual(
      protocol === 'v2' ? 'ended' : expect.objectContaining({ name: 'TransportError' }),
    );
    expect(h.service.entries.filter(({ text }) => text.includes('stream'))).toHaveLength(1);
  });

  it('stops at the present end if asked to, also beside an open stream', async () => {
    const h = await open(protocol);
    await h.load();
    h.follow();
    await settle(100);
    h.service.turn(AGENT, 'Second question', 'Second answer', false);
    const once = h.follow({ once: true });
    await settle(100);
    expect(once.end).toBe('ended');
    expect(h.holder.texts()).toEqual([
      'First question',
      'First answer',
      'Second question',
      'Second answer',
    ]);
  });

  it('shows a text once that two streams bring while it is written', async () => {
    const h = await open(protocol);
    await h.load();
    h.follow();
    await settle(100);
    const { service } = h;
    service.startTurn(AGENT, 'Second question');
    service.fragment(AGENT, 'The second ');
    await settle();
    // Unrecorded pieces are only known to the open stream.
    const early = h.follow({ once: true });
    await settle(100);
    expect(early.end).toBe('ended');
    service.fragment(AGENT, 'ans');
    await settle();
    expect(h.holder.texts().slice(2)).toEqual(['Second question', 'The second ans']);
    const recorded = service.add(
      AGENT,
      { type: 'message', role: 'assistant', content: 'The second answer' },
      null,
      false,
    );
    const once = h.follow({ once: true });
    await settle(100);
    expect(once.end).toBe('ended');
    expect(h.holder.texts().slice(2)).toEqual(['Second question', 'The second answer']);
    // The open stream is late with a last piece and the same recorded text.
    const log = service.log(AGENT);
    service.fragment(AGENT, 'wer', recorded.sequence - 1);
    service.frame(protocol === 'v2' ? log.frame(recorded) : log.oldFrame(recorded));
    await settle();
    expect(h.holder.texts().slice(2)).toEqual(['Second question', 'The second answer']);
    service.fragment(AGENT, 'More');
    await settle();
    expect(h.holder.texts().slice(2)).toEqual(['Second question', 'The second answer', 'More']);
  });

  it('shows a text once that two streams bring in alternating pieces', async () => {
    const h = await open(protocol);
    await h.load();
    h.follow();
    h.follow();
    await settle(100);
    expect(h.service.streaming).toBe(2);
    h.service.startTurn(AGENT, 'Second question');
    const answer = { type: 'message', role: 'assistant', content: 'The second answer' };
    const recorded = h.service.add(AGENT, answer, null, false);
    const log = h.service.log(AGENT);
    const frames = protocol === 'v2' ? log.frame(recorded) : log.oldFrame(recorded);
    // Every piece goes to both streams before the next one does.
    for (const piece of frames.split('\n\n').filter(Boolean)) {
      h.service.frame(`${piece}\n\n`);
      await settle();
    }
    expect(h.holder.texts().slice(2)).toEqual(['Second question', 'The second answer']);
    expect(h.holder.conversation.messages.at(-1)).toMatchObject({ status: 'complete' });
  });

  it.each([
    ['another account', { id: 'bob', handle: 'Bob', visitor: false, capabilities: [] }],
    ['no sign-in', undefined],
  ])('does not open under %s', async (_, user) => {
    const service = readService(protocol);
    service.state.identity = user ? { status: 'authenticated', user } : { status: 'anonymous' };
    const connecting = outcome(
      connect(service.connect(), createReadRuntime(), AGENT, new AbortController().signal, {
        user: VIEWER,
        place,
      }).then(() => {}),
    );
    await settle(500);
    // The two tell the person different things.
    if (user) expect(connecting.end).toBeInstanceOf(IdentityChangedError);
    else expect(connecting.end).toMatchObject({ message: 'Sign in to open this Agent.' });
    expect(sessionStorage).toHaveLength(0);
    expect(service.entries.map(({ text }) => text)).toEqual(['account']);
  });

  it('asks the server who is signed in before something is sent', async () => {
    const h = await open(protocol);
    h.service.entries.length = 0;
    const same = outcome(h.account!.check());
    await settle(100);
    expect(same.end).toBe('ended');
    expect(h.service.entries.map(({ text }) => text)).toEqual(['account']);
    h.service.state.identity = {
      status: 'authenticated',
      user: { id: 'bob', handle: 'Bob', visitor: false, capabilities: [] },
    };
    expect(h.account!.requireCurrent).not.toThrow();
    const other = outcome(h.account!.check());
    await settle(100);
    expect(isIdentityChanged(other.end)).toBe(true);
    expect(h.account!.requireCurrent).toThrow(IdentityChangedError);
  });

  it('gives errors on unchanged', async () => {
    const h = await open(protocol);
    await h.load();
    h.service.next(protocol === 'v2' ? 'stream' : 'old stream', refuse(429, 'rate_limited', 20));
    const stream = h.follow();
    await settle(100);
    expect(stream.end).toMatchObject({ status: 429, code: 'rate_limited', retryAfterMs: 20_000 });
  });

  it('reads the details, and refuses those of another place', async () => {
    const h = await open(protocol);
    const reading = h.connection.readDetails(place, h.visit.signal);
    await settle(100);
    expect(await reading).toMatchObject({ detail: { id: AGENT }, workspace: { id: 'wsp_1' } });
    const other = outcome(
      h.connection.readDetails({ ...place, sandboxId: 'sbx_2' }, h.visit.signal).then(() => {}),
    );
    await settle(100);
    expect(other.end).toMatchObject({ message: 'Agent projections changed identity.' });
  });

  it('reports nothing after it was cancelled', async () => {
    const h = await open(protocol);
    const loading = h.begin();
    await settle(5);
    h.visit.abort();
    await settle(100);
    // The two clients name a cancelled request differently.
    expect(loading.end).toBeInstanceOf(Error);
    expect(h.holder.seen).toEqual([]);
  });

  it('names the account that was checked and the place of its records', async () => {
    const { account } = await open(protocol);
    expect(account).toMatchObject({
      user: VIEWER,
      record: {
        key: expect.stringContaining(AGENT),
        epoch: expect.any(String),
        storage: expect.objectContaining({ setItem: expect.any(Function) }),
      },
    });
    expect(account!.requireCurrent).not.toThrow();
    sessionStorage.clear();
    expect(account!.requireCurrent).toThrow(IdentityChangedError);
  });
});

describe('the new protocol', () => {
  it('ends every kind of read under another account', async () => {
    const h = await open('v2');
    await h.load();
    h.service.state.identity = {
      status: 'authenticated',
      user: { id: 'bob', handle: 'Bob', visitor: false, capabilities: [] },
    };
    const stream = h.follow();
    await settle(100);
    expect(isIdentityChanged(stream.end)).toBe(true);
    expect(h.service.streaming).toBe(0);
  });

  it('has no part that answers with events, and the older one does', async () => {
    expect((await open('v2')).connection.answer).toBeUndefined();
    sessionStorage.clear();
    const { connection, holder } = await open('v1');
    const read = connection.answer!(holder.conversation, holder.report);
    read({ type: 'RUN_STARTED', threadId: AGENT, runId: '5', cursor: 5 });
    expect(holder.conversation.activeRunId).toBe('5');
  });

  it('checks the account again before a second load of the older protocol', async () => {
    const h = await open('v1');
    await h.load();
    h.service.state.identity = {
      status: 'authenticated',
      user: { id: 'bob', handle: 'Bob', visitor: false, capabilities: [] },
    };
    expect(isIdentityChanged(await h.load())).toBe(true);
  });

  it('shows the parts of a message as they come, and completes it after a new connection', async () => {
    const { connection, holder, load } = await open('v1');
    await load();
    const run = { threadId: AGENT, runId: '5' };
    const message = { ...run, messageId: 'msg_6' };
    const first = connection.answer!(holder.conversation, holder.report);
    first({ type: 'RUN_STARTED', ...run, cursor: 5 });
    first({ type: 'TEXT_MESSAGE_START', ...message, role: 'assistant' });
    first({ type: 'TEXT_MESSAGE_CONTENT', ...message, delta: 'The sec' });
    expect(holder.texts().at(-1)).toBe('The sec');
    const second = connection.answer!(holder.conversation, holder.report);
    second({ type: 'TEXT_MESSAGE_START', ...message, role: 'assistant' });
    second({ type: 'TEXT_MESSAGE_CONTENT', ...message, delta: 'The second answer' });
    expect(holder.texts().at(-1)).toBe('The sec');
    second({ type: 'TEXT_MESSAGE_END', ...message, cursor: 6 });
    expect(holder.texts().at(-1)).toBe('The second answer');
    expect(holder.texts()).toHaveLength(3);
  });

  it('shows a message once, also if two readers of the older protocol alternate', async () => {
    const { connection, holder, load } = await open('v1');
    await load();
    const readers = [0, 1].map(() => connection.answer!(holder.conversation, holder.report));
    const run = { threadId: AGENT, runId: '5' };
    const message = { ...run, messageId: 'msg_6' };
    for (const event of [
      { type: 'RUN_STARTED', ...run, cursor: 5 },
      { type: 'TEXT_MESSAGE_START', ...message, role: 'assistant' },
      { type: 'TEXT_MESSAGE_CONTENT', ...message, delta: 'The second ' },
      { type: 'TEXT_MESSAGE_CONTENT', ...message, delta: 'answer' },
      { type: 'TEXT_MESSAGE_END', ...message, cursor: 6 },
    ])
      for (const read of readers) read(event);
    expect(holder.texts()).toEqual(['First question', 'First answer', 'The second answer']);
  });

  const rules = (review: boolean) => ({
    'Preference-Applied': 'cma-external-approval-v1',
    'CMA-Approval-Review-Origin': 'https://review.test',
    'CMA-External-Approval-Action': review ? 'review' : 'none',
  });

  it('refuses reviews after the stream named other rules, also for an older history', async () => {
    const h = await open('v2');
    const answer = (value: unknown) => {
      const response = json(value);
      for (const [name, text] of Object.entries(rules(true))) response.headers.set(name, text);
      return response;
    };
    const log = h.service.log(AGENT);
    h.service.next('head', answer(log.head()));
    const history = h.service.hold('events');
    h.begin();
    await settle(100);
    expect(h.holder.conversation.externalApprovalReviewPolicy).toBeDefined();
    h.service.next(
      'stream',
      new Response(new ReadableStream(), {
        headers: { 'content-type': 'text/event-stream', ...rules(false) },
      }),
    );
    const stream = h.follow();
    await settle(100);
    expect(stream.end).toMatchObject({ reason: 'policy' });
    expect(h.holder.conversation.externalApprovalReviewPolicy).toBeUndefined();
    history(answer(log.page(200)));
    await settle(100);
    expect(h.holder.history).toBe('complete');
    expect(h.holder.conversation.externalApprovalReviewPolicy).toBeUndefined();
  });

  it('names what the page has to look at', async () => {
    const h = await open('v2');
    await h.load();
    const news: unknown[] = [];
    void h.connection
      .follow({ signal: h.visit.signal, from: h.holder.conversation }, (fact) => {
        h.holder.report(fact);
        if (fact.type === 'event' && fact.about) news.push(fact.about.news);
      })
      .catch(() => {});
    await settle(100);
    h.service.add(AGENT, { type: 'conversation_available' });
    h.service.add(AGENT, { type: 'status_changed', from: 'paused', to: 'ready' });
    h.service.add(AGENT, { type: 'status_changed', from: 'ready', to: 'working' });
    await settle();
    expect(news).toEqual(['prepared', 'resumed']);
  });
});
