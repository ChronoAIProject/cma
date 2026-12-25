import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, type V2CommandStatus } from '@cma/client';
import { deferred } from '../../data/testing/deferred.test-support';
import { AGENT_DETAIL, AGENT_TRANSCRIPT } from '../../test/agent';
import { workspaceFixture } from '../../test/hierarchy';
import type { AgentResourceState } from '../controllerTypes';
import { conversationFromTranscript } from '../conversation';
import type { AgentV2Session } from '../transport/client';
import { commandStatus, queuedStatus } from '../transport/controls.fixture';
import { IdentityChangedError } from '../transport/identity';
import { agentTransportJournal } from '../transport/journal';
import { ActionWatch, type ActionOwner } from './actionWatch';
import type { Commands } from './connection';
import type { StopTarget } from './stop';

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
const target: StopTarget = { turn: '1', responseId: 'resp_1' };
const going = commandStatus(null) as V2CommandStatus;
const queued = queuedStatus() as V2CommandStatus;
const completed = commandStatus(null, 1, true) as V2CommandStatus;
const failed = { ...going, status: 'failed', delivery: 'runtime_lost' } as V2CommandStatus;
const cancel = { type: 'cancel' } as const;
const steer = { type: 'steer', text: 'Shorter' } as const;

/** A tab that has saved an action. After `start` its conversation is open, with a running reply. */
function prepare(command: typeof cancel | typeof steer = cancel, answered = true) {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const accept = (key: string, commandId: string) => journal.acceptedControl(key, commandId);
  const save = (key: string, commandId?: string, saved = command) => {
    journal.retainControl({
      key,
      responseId: 'resp_1',
      commandId: null,
      body: { command: saved, turn_sequence: 1, expected_agent_revision: 10 },
    });
    if (commandId) accept(key, commandId);
  };
  save('original', answered ? 'cmd_control' : undefined);
  const state = {
    status: 'ready' as const,
    detail: AGENT_DETAIL,
    workspace: workspaceFixture(),
    conversation: conversationFromTranscript(AGENT_TRANSCRIPT),
    v2: { journal } as AgentV2Session,
  };
  const now = { running: target as StopTarget | undefined, requesting: false, loading: false };
  const readAt: number[] = [];
  const answer = vi.fn<Commands['status']>(async () => going);
  const status = vi.fn<Commands['status']>((id, signal) => {
    readAt.push(Date.now());
    return answer(id, signal);
  });
  const findStop = vi.fn<Commands['findStop']>(async () => {});
  const ended = vi.fn();
  const owner = {
    state: (): AgentResourceState => ({ ...state, historyLoading: now.loading }),
    commands: () => ({ status, findStop }),
    running: () => now.running,
    undelivered: () => [],
    messages: () => [],
    requesting: () => now.requesting,
    report: vi.fn<ActionOwner['report']>(),
    beginCheck: vi.fn<ActionOwner['beginCheck']>(() => ended),
    hurryStream: vi.fn<ActionOwner['hurryStream']>(),
    changed: vi.fn(),
    identityChanged: vi.fn((error: unknown) => error instanceof IdentityChangedError),
  } satisfies ActionOwner;
  const watch = new ActionWatch(owner);
  const start = () => {
    watch.changed();
    watch.permit(true);
  };
  const results = () =>
    owner.report.mock.calls.map(([event]) => (event.type === 'delivery' ? event.result : event));
  return { ...owner, watch, start, save, accept, now, readAt, answer, findStop, ended, results };
}

describe('what became of an accepted action', () => {
  it('asks at once, early and then at the regular time, and never twice at once', async () => {
    const h = prepare();
    const first = deferred<V2CommandStatus>();
    h.answer.mockReturnValueOnce(first.promise);
    h.start();
    await advance(100);
    h.start();
    await advance(150);
    expect(h.readAt).toEqual([0]);
    first.resolve(going);
    await advance(1000);
    expect(h.readAt).toEqual([0, 500, 1250]);
  });

  it.each([going, queued])(
    'learns the end at the regular time, whatever the early question has brought',
    async (before) => {
      const h = prepare();
      h.answer.mockImplementation(async () => (Date.now() >= 700 ? completed : going));
      h.answer.mockImplementationOnce(async () => before);
      h.start();
      await advance(999);
      expect(h.readAt).toEqual([0, 250]);
      expect(h.hurryStream).not.toHaveBeenCalledWith(true);
      await advance(1);
      expect(h.readAt).toEqual([0, 250, 1000]);
      expect(h.hurryStream).toHaveBeenLastCalledWith(true);
      expect(h.results().at(-1)).toBe('delivered');
      await advance(60_000);
      expect(h.readAt).toHaveLength(3);
    },
  );

  it('compares the regular answers only with each other', async () => {
    const h = prepare();
    h.answer.mockImplementationOnce(async () => queued);
    h.start();
    await advance(4000);
    // The second regular answer has news, the third one has none.
    expect(h.readAt).toEqual([0, 250, 1000, 2000, 4000]);
  });

  it('counts an early question that takes too long as the regular one', async () => {
    const h = prepare();
    h.start();
    await advance(249);
    const late = deferred<V2CommandStatus>();
    h.answer.mockReturnValueOnce(late.promise);
    await advance(1001);
    expect(h.readAt).toEqual([0, 250]);
    late.resolve(going);
    await advance(1999);
    expect(h.readAt).toHaveLength(2);
    await advance(1);
    expect(h.readAt).toEqual([0, 250, 3250]);
  });

  it.each(['hidden', 'ended', 'slow', 'read again'])(
    'keeps only the regular time if the early question has lost its reason (%s)',
    async (reason) => {
      const h = prepare();
      const first = deferred<V2CommandStatus>();
      if (reason === 'slow') h.answer.mockReturnValueOnce(first.promise);
      h.start();
      await advance(reason === 'slow' ? 2751 : 0);
      first.resolve(going);
      if (reason === 'ended') {
        h.now.running = undefined;
        h.now.loading = true;
      }
      if (reason === 'read again') h.watch.changed(true);
      if (reason === 'hidden') {
        h.watch.permit(false);
        h.watch.permit(true);
      }
      await advance();
      const count = h.readAt.length;
      await advance(999);
      expect(h.readAt).toHaveLength(count);
      await advance(1);
      expect(h.readAt).toHaveLength(count + 1);
    },
  );

  it.each([
    { status: 429, named: 3000, early: false },
    { status: 503, named: 3000, early: false },
    { status: 429, named: 3000, early: true },
    { status: 503, named: 3000, early: true },
    { status: 503, named: undefined, early: true },
  ])(
    'waits after a failure ($status, named $named, early $early)',
    async ({ status, named, early }) => {
      const h = prepare();
      if (early) h.answer.mockImplementationOnce(async () => going);
      h.answer.mockRejectedValueOnce(new ApiError(status, 'Busy', undefined, undefined, named));
      h.start();
      const at = early ? 250 : 0;
      await advance(at + (named ?? 2000) - 1);
      h.watch.permit(false);
      h.watch.permit(true);
      expect(h.readAt).toHaveLength(early ? 2 : 1);
      expect(h.watch.problem).toBeUndefined();
      expect(h.results()).not.toContain('unreadable');
      await advance(1);
      expect(h.readAt.at(-1)).toBe(at + (named ?? 2000));
      // The early question belongs to the first answer only.
      const count = h.readAt.length;
      await advance(250);
      expect(h.readAt).toHaveLength(count);
    },
  );

  it('keeps the time that the server has named when it is asked for again', async () => {
    const h = prepare();
    h.answer.mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 20_000));
    h.start();
    await advance(5000);
    h.watch.changed(true);
    h.watch.close();
    h.start();
    await advance(14_999);
    expect(h.readAt).toEqual([0]);
    await advance(1);
    expect(h.readAt).toEqual([0, 20_000]);
  });

  it('asks at most ten times in a minute, not while hidden, and at once on return', async () => {
    const h = prepare();
    h.start();
    await advance(60_000);
    expect(h.readAt.length).toBeGreaterThan(2);
    expect(h.readAt.length).toBeLessThanOrEqual(10);
    const count = h.readAt.length;
    h.watch.permit(false);
    await advance(60_000);
    expect(h.readAt).toHaveLength(count);
    h.answer.mockImplementation(async () => completed);
    h.watch.permit(true);
    await advance(60_000);
    expect(h.readAt.slice(count)).toEqual([120_000]);
  });

  it('hurries the stream once for the accepted Stop and once for its end', async () => {
    const h = prepare();
    h.start();
    await advance(500);
    expect(h.hurryStream.mock.calls).toEqual([[]]);
    h.answer.mockImplementation(async () => completed);
    await advance(1000);
    expect(h.hurryStream.mock.calls).toEqual([[], [true]]);
    h.watch.changed(true);
    await advance(1000);
    expect(h.hurryStream).toHaveBeenCalledTimes(2);
  });

  it.each([undefined, { turn: '2', responseId: 'resp_2' }])(
    'asks about a Stop of an earlier response only while the history is incomplete (running: %o)',
    async (running) => {
      const h = prepare();
      h.now.running = running;
      h.now.loading = true;
      h.start();
      await advance(1500);
      expect(h.readAt).toEqual([0, 1000]);
      h.now.loading = false;
      h.answer.mockImplementation(async () => completed);
      await advance(60_000);
      expect(h.readAt).toHaveLength(2);
      expect(h.hurryStream).not.toHaveBeenCalled();
    },
  );

  it('does not hurry the stream for the end of an earlier response', async () => {
    const h = prepare();
    h.now.running = { turn: '2', responseId: 'resp_2' };
    h.now.loading = true;
    h.answer.mockImplementation(async () => completed);
    h.start();
    await advance(5000);
    expect(h.readAt).toEqual([0]);
    expect(h.hurryStream).not.toHaveBeenCalled();
  });

  it('leaves the stream alone while nobody looks, and for an action that stops nothing', async () => {
    const h = prepare();
    h.watch.changed();
    await advance(5000);
    expect(h.hurryStream).not.toHaveBeenCalled();

    sessionStorage.clear();
    const other = prepare(steer);
    other.answer.mockImplementation(async () => completed);
    other.start();
    await advance(5000);
    expect(other.hurryStream).not.toHaveBeenCalled();
    expect(other.report).not.toHaveBeenCalled();
  });

  it.each(['the response has ended', 'another request was saved', 'another account'])(
    'drops an answer that is out of date (%s)',
    async (reason) => {
      const h = prepare();
      const late = deferred<V2CommandStatus>();
      h.answer.mockReturnValueOnce(late.promise);
      h.start();
      if (reason === 'the response has ended') h.now.running = undefined;
      if (reason === 'another request was saved') h.save('next', 'cmd_next');
      if (reason === 'another account') late.reject(new IdentityChangedError());
      else late.resolve(completed);
      await advance();
      expect(h.results()).not.toContain('delivered');
      expect(h.hurryStream).not.toHaveBeenCalledWith(true);
      expect(h.identityChanged).toHaveBeenCalledTimes(reason === 'another account' ? 1 : 0);
    },
  );

  it('does not ask again after an answer about another response', async () => {
    const h = prepare();
    h.answer.mockImplementation(async () => commandStatus(null, 2) as V2CommandStatus);
    h.start();
    await advance(60_000);
    expect(h.readAt).toHaveLength(1);
    expect(h.report).toHaveBeenCalledExactlyOnceWith({
      type: 'delivery',
      target,
      commandId: 'cmd_control',
      result: 'unreadable',
      saved: [{ state: 'accepted', commandId: 'cmd_control', revision: 10 }],
    });
  });

  it('asks once more about a final answer when the conversation was read again', async () => {
    const h = prepare();
    h.answer.mockImplementation(async () => completed);
    h.start();
    await advance(60_000);
    h.watch.changed();
    await advance(60_000);
    expect(h.readAt).toEqual([0]);
    h.watch.changed(true);
    await advance(60_000);
    expect(h.readAt).toEqual([0, 120_000]);
  });
});

describe('what a person has to know about it', () => {
  it.each([
    [failed, 'failed'],
    [new ApiError(403, 'Denied'), 'unreadable'],
  ] as const)(
    'says that another action has failed, until there is a new one',
    async (end, problem) => {
      const h = prepare(steer);
      h.answer.mockImplementation(async () => {
        if (end instanceof Error) throw end;
        return end;
      });
      h.start();
      await advance(1000);
      expect(h.watch.problem).toBe(problem);
      expect(h.report).not.toHaveBeenCalled();
      h.watch.changed(true);
      expect(h.watch.problem).toBe(problem);
      h.save('next', 'cmd_next');
      h.watch.changed();
      expect(h.watch.problem).toBeUndefined();
    },
  );

  it.each([cancel, steer])(
    'asks once more about what it could not read when access is back (%o)',
    async (command) => {
      const h = prepare(command);
      h.answer.mockRejectedValueOnce(new ApiError(403, 'Denied'));
      h.answer.mockImplementation(async () => completed);
      h.start();
      await advance(1000);
      h.watch.permit(false);
      h.watch.permit(true);
      await advance(59_000);
      expect(h.readAt).toEqual([0]);
      const comeBack = async () => {
        h.watch.permit(false);
        h.watch.lookAgain();
        h.watch.changed();
        h.watch.permit(true);
        await advance(1000);
      };
      await comeBack();
      await comeBack();
      expect(h.readAt).toEqual([0, 60_000]);
      expect(h.watch.problem).toBeUndefined();
    },
  );

  it('leaves a Stop that has failed to the state of Stop', async () => {
    const h = prepare();
    h.answer.mockImplementation(async () => failed);
    h.start();
    await advance(1000);
    expect(h.watch.problem).toBeUndefined();
    expect(h.results().at(-1)).toBe('failed');
  });
});

describe('a Stop that was saved without an answer', () => {
  it('looks for the answer once, and once more when the conversation was read again', async () => {
    const h = prepare(cancel, false);
    h.start();
    await advance(60_000);
    expect(h.findStop).toHaveBeenCalledOnce();
    expect(h.beginCheck).toHaveBeenCalledExactlyOnceWith(target);
    expect(h.ended).toHaveBeenCalledExactlyOnceWith({
      saved: [{ state: 'repeatable', revision: 10 }],
      retryAt: undefined,
    });
    h.watch.changed(true);
    await advance(60_000);
    expect(h.findStop).toHaveBeenCalledTimes(2);
    expect(h.readAt).toEqual([]);
  });

  it('follows the Stop if the lookup finds that it was accepted', async () => {
    const h = prepare(cancel, false);
    h.findStop.mockImplementation(async () => h.accept('original', 'cmd_control'));
    h.ended.mockImplementation(() => h.watch.changed());
    h.start();
    await advance();
    expect(h.readAt).toEqual([0]);
  });

  it('leaves a request of this page alone, also after it has ended without an answer', async () => {
    const h = prepare(steer);
    h.start();
    h.now.requesting = true;
    h.save('pressed', undefined, cancel);
    h.watch.changed();
    h.now.requesting = false;
    h.watch.changed();
    await advance(60_000);
    expect(h.findStop).not.toHaveBeenCalled();
  });

  it('waits for a request that goes on, and is not needed if that has brought an answer', async () => {
    const h = prepare(cancel, false);
    h.now.requesting = true;
    h.start();
    await advance(5000);
    expect(h.findStop).not.toHaveBeenCalled();
    h.accept('original', 'cmd_control');
    h.now.requesting = false;
    h.watch.changed();
    await advance(5000);
    expect(h.findStop).not.toHaveBeenCalled();
    expect(h.readAt.length).toBeGreaterThan(0);
  });

  it('ends what it has begun when nobody looks any more, and begins again on return', async () => {
    const h = prepare(cancel, false);
    h.findStop.mockImplementationOnce(
      (signal) =>
        new Promise((_, reject) => {
          signal.addEventListener('abort', () => reject(signal.reason as Error));
        }),
    );
    h.start();
    await advance(100);
    expect(h.ended).not.toHaveBeenCalled();
    h.watch.permit(false);
    await advance(5000);
    expect(h.ended).toHaveBeenCalledOnce();
    expect(h.findStop).toHaveBeenCalledOnce();
    h.watch.permit(true);
    await advance(5000);
    expect(h.findStop).toHaveBeenCalledTimes(2);
    expect(h.ended).toHaveBeenCalledTimes(2);
  });

  it('leaves the answer to a person who has asked since it was cut off', async () => {
    const h = prepare(cancel, false);
    h.start();
    h.watch.permit(false);
    h.now.requesting = true;
    h.watch.permit(true);
    await advance(5000);
    h.now.requesting = false;
    h.watch.changed();
    await advance(5000);
    expect(h.findStop).toHaveBeenCalledOnce();
    expect(h.beginCheck).toHaveBeenCalledOnce();
  });

  it('reports the time that the server has named, and keeps to it', async () => {
    const h = prepare(cancel, false);
    h.findStop.mockRejectedValueOnce(new ApiError(429, 'Busy', undefined, undefined, 20_000));
    h.start();
    await advance(5000);
    expect(h.ended).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ retryAt: 20_000 }));
    h.watch.holdLookup(20_000);
    h.watch.changed(true);
    await advance(14_999);
    expect(h.findStop).toHaveBeenCalledOnce();
    await advance(1);
    expect(h.findStop).toHaveBeenCalledTimes(2);
  });
});
