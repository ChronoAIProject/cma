import { TransportError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../../data/testing/deferred.test-support';
import { AGENT_DETAIL, AGENT_TRANSCRIPT } from '../../test/agent';
import { harness } from '../transport/controller.fixture';
import { pendingApproval } from '../transport/controls.fixture';
import { confirmed, openLive } from './openLive.fixture';
import { preparationBackoff } from './preparation';

const firstMessage = { state: 'execution_observed' as const, queuedAt: AGENT_DETAIL.createdAt };
const started = { ...AGENT_DETAIL, firstMessage };
const starting = { ...started, status: 'starting' as const };

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const advance = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

/** An open Agent that the server still prepares. It was asked about for the first time. */
async function preparing(detail: typeof AGENT_DETAIL = starting) {
  const h = harness();
  const readAgent = vi.spyOn(h.client, 'readAgent').mockResolvedValue(detail);
  const opened = openLive(h.client, 'alice');
  await advance();
  expect(opened.ready()).toMatchObject({ detail, historyLoading: false });
  readAgent.mockClear();
  h.snapshot.mockClear();
  h.currentUser.mockClear();
  return { ...h, ...opened, readAgent };
}

it('opens the stream and asks about the preparation although no timer ever fires', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] });
  const h = harness();
  const readAgent = vi.spyOn(h.client, 'readAgent').mockResolvedValue(starting);
  const { ready, close } = openLive(h.client, 'alice');
  for (let turn = 0; turn < 50; turn += 1) await new Promise((next) => setImmediate(next));
  expect(ready()).toMatchObject({ detail: starting, historyLoading: false });
  const paths = h.fetch.mock.calls.map(([url]) => String(url));
  expect(paths.filter((path) => path.startsWith('/api/v2/agents/agt_1/events?'))).toHaveLength(1);
  // The first time belongs to the opening.
  expect(readAgent).toHaveBeenCalledTimes(2);
  close();
});

it('names the begin of a read that the server answered, and refuses another Agent', async () => {
  const h = await preparing();
  const read = () => h.live.snapshot().preparation.read;
  const before = read();
  const answer = deferred<typeof starting>();
  h.readAgent.mockReturnValueOnce(answer.promise);
  const opened = performance.now();
  await advance(1000);
  expect(h.readAgent).toHaveBeenCalledOnce();
  await advance(300);
  expect(read()).toBe(before);
  answer.resolve(starting);
  await advance();
  expect(read()).toEqual({ startedAt: opened + 1000, epoch: confirmed.epoch });

  h.readAgent.mockResolvedValue({ ...starting, id: 'another-agent' });
  const last = read();
  await advance(3000);
  expect(read()).toBe(last);
  expect(h.live.snapshot().preparation.failure).toBeInstanceOf(Error);
  h.close();
});

it.each(['alice', 'bob'])(
  'uses one account read for the new step and the history, then rechecks before showing it (%s)',
  async (finalOwner) => {
    const h = await preparing();
    const { conversation } = h.ready();
    const transition = deferred<string | undefined>();
    const final = deferred<string | undefined>();
    const history = deferred<typeof AGENT_TRANSCRIPT>();
    h.currentUser
      .mockResolvedValueOnce('alice')
      .mockReturnValueOnce(transition.promise)
      .mockReturnValueOnce(final.promise);
    h.readAgent.mockResolvedValue(started);
    vi.mocked(h.client.readAgentTranscript).mockReturnValue(history.promise);
    await advance(1000);
    expect(h.currentUser).toHaveBeenCalledTimes(2);
    expect(h.readAgent).toHaveBeenCalledOnce();
    expect(h.ready().detail).toEqual(starting);
    expect(h.snapshot).not.toHaveBeenCalled();

    transition.resolve('alice');
    await advance();
    expect(h.snapshot).toHaveBeenCalledOnce();
    expect(h.readAgent).toHaveBeenCalledTimes(2);
    expect(h.currentUser).toHaveBeenCalledTimes(2);
    expect(h.ready().detail).toEqual(started);
    expect(h.ready().conversation).toBe(conversation);

    history.resolve({ agentId: 'agt_1', throughSeq: 0, turns: [] });
    await advance();
    expect(h.currentUser).toHaveBeenCalledTimes(3);
    const { v2 } = h.ready();
    final.resolve(finalOwner);
    await advance();
    if (finalOwner === 'alice') {
      expect(h.live.snapshot().preparation).toMatchObject({ step: { status: 'ready' } });
      expect(h.ready().v2).toBe(v2);
    } else {
      expect(h.live.snapshot().state).toMatchObject({
        status: 'error',
        message: expect.stringContaining('sign-in changed'),
      });
      expect(() => v2!.journal.requireCurrent()).toThrow('sign-in changed');
    }
    h.close();
  },
);

it('shows no new step and reads no history if the account changes before', async () => {
  const h = await preparing();
  h.currentUser.mockResolvedValueOnce('alice').mockResolvedValueOnce('bob');
  h.readAgent.mockResolvedValue(started);
  const shown = vi.fn();
  h.live.subscribe(() => shown(h.live.snapshot().state));
  await advance(1000);
  expect(h.readAgent).toHaveBeenCalledOnce();
  expect(h.snapshot).not.toHaveBeenCalled();
  expect(shown).not.toHaveBeenCalledWith(expect.objectContaining({ detail: started }));
  expect(shown).toHaveBeenLastCalledWith(expect.objectContaining({ status: 'error' }));
  h.close();
});

it('keeps an unanswered action and the chosen protocol through a step', async () => {
  const h = await preparing();
  const select = vi.spyOn(h.client.agentTransport!, 'openForLoad');
  const pending = h.ready().v2!.journal.retainControl(pendingApproval());
  h.readAgent.mockResolvedValue({ ...AGENT_DETAIL, firstMessage: undefined });
  await advance(1000);
  expect(h.ready()).toMatchObject({
    detail: { status: 'ready' },
    conversation: { agentIncarnation: 'a'.repeat(64) },
  });
  expect(h.ready().v2!.journal.readControl()).toEqual(pending);
  expect(h.snapshot).toHaveBeenCalledOnce();
  expect(h.currentUser).toHaveBeenCalledTimes(3);
  expect(select).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
  h.close();
});

it('asks less often while nothing changes, not at all while hidden, and never after the end', async () => {
  const h = await preparing();
  await advance(30_000);
  expect(h.readAgent.mock.calls.length).toBeLessThanOrEqual(9);
  expect(h.snapshot).not.toHaveBeenCalled();
  h.live.permit(undefined);
  h.readAgent.mockClear();
  await advance(30_000);
  expect(h.readAgent).not.toHaveBeenCalled();
  h.readAgent.mockResolvedValue({ ...AGENT_DETAIL, firstMessage: undefined });
  h.live.permit(confirmed);
  await advance(1000);
  expect(h.ready().detail.status).toBe('ready');
  h.readAgent.mockClear();
  await advance(30_000);
  expect(h.readAgent).not.toHaveBeenCalled();
  h.close();
});

it('takes a failure back once the server has answered again', async () => {
  const h = await preparing();
  const failure = () => h.live.snapshot().preparation.failure;
  h.readAgent.mockRejectedValueOnce(new TransportError('connection lost'));
  await advance(1000);
  expect(failure()).toBeInstanceOf(TransportError);
  await advance(10_000);
  expect(h.ready().detail).toEqual(starting);
  expect(failure()).toBeUndefined();
  h.close();
});

it('begins a second preparation without the step that the first one reached', async () => {
  const h = await preparing();
  h.readAgent.mockResolvedValue({ ...AGENT_DETAIL, firstMessage: undefined });
  await advance(1000);
  expect(h.live.snapshot().preparation.step).toEqual({ status: 'ready' });
  h.readAgent.mockResolvedValue(starting);
  h.live.refreshDetails();
  await advance();
  expect(h.ready().detail.status).toBe('starting');
  expect(h.live.snapshot().preparation.step).toBeUndefined();
  h.close();
});

it('does not read the history while the delivery of the first message stays unchanged', async () => {
  const h = await preparing(started);
  await advance(30_000);
  expect(h.readAgent).toHaveBeenCalled();
  expect(h.snapshot).not.toHaveBeenCalled();
  h.close();
});

it('asks at once when the stream says that the conversation is available, once a second at most', async () => {
  const h = await preparing();
  await advance(12_000);
  h.readAgent.mockClear();
  for (let sequence = 1; sequence <= 10; sequence += 1) {
    h.durable(sequence, { type: 'conversation_available' });
    await advance(90);
  }
  const asked = h.readAgent.mock.calls.length;
  expect(asked).toBeLessThanOrEqual(1);
  await advance(1000);
  expect(h.readAgent).toHaveBeenCalledTimes(asked + 1);
  h.close();
});

it('bounds the waits between two questions', () => {
  vi.mocked(Math.random).mockReturnValue(0);
  expect([0, 1, 2, 3, 50].map(preparationBackoff)).toEqual([900, 1800, 3600, 4500, 4500]);
  vi.mocked(Math.random).mockReturnValue(1);
  expect(preparationBackoff(50)).toBe(5500);
});
