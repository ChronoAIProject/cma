import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { deferred } from '../../data/testing/deferred.test-support';
import { QueuedInputOutcomes } from '../QueuedInputOutcomes';
import { AgentV2Session } from './client';
import { harness, json, queuedPage } from './controller.fixture';
import { agentTransportJournal } from './journal';
import { useQueuedInputs } from './queuedInputsStatus';

const { refreshReviews } = vi.hoisted(() => ({ refreshReviews: vi.fn() }));

vi.mock(import('./commandReviews'), () => {
  const reviews = { current: undefined, setRevision: refreshReviews };
  return { useCommandReviews: () => reviews };
});

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const unchangedIdentity = () => false;
const emptyQueue = () => json({ ...queuedPage(), data: [] });

function fixture() {
  const h = harness();
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const session = new AgentV2Session(h.sdk, journal, 'alice', {
    storage: sessionStorage,
    currentUser: h.currentUser,
  });
  return { ...h, journal, session };
}

it.each([true, false])(
  'uses live turn activity for cadence after resumed queue authorization changes to %s',
  async (active) => {
    const h = fixture();
    const hook = renderHook(
      ({ enabled, active }) => useQueuedInputs(h.session, enabled, active, '', unchangedIdentity),
      { initialProps: { enabled: true, active: !active } },
    );
    await advance(0);
    expect(h.listQueued).toHaveBeenCalledOnce();
    hook.rerender({ enabled: false, active: !active });
    await advance(65_000);

    const authorization = deferred<string>();
    h.currentUser.mockReturnValueOnce(authorization.promise);
    hook.rerender({ enabled: true, active: !active });
    await advance(0);
    expect(h.listQueued).toHaveBeenCalledOnce();
    expect(h.currentUser).toHaveBeenCalledTimes(3);
    hook.rerender({ enabled: true, active });
    await act(async () => authorization.resolve('alice'));
    expect(h.listQueued).toHaveBeenCalledTimes(2);
    expect(h.currentUser).toHaveBeenCalledTimes(4);

    if (active) {
      h.listQueued.mockImplementation(async () =>
        json(queuedPage('Queued during the resumed turn')),
      );
      await advance(9_999);
      expect(h.listQueued).toHaveBeenCalledTimes(2);
      await advance(1);
      expect(h.listQueued).toHaveBeenCalledTimes(3);
      expect(hook.result.current.items.map(({ input }) => input)).toEqual([
        'Queued during the resumed turn',
      ]);
    } else {
      await advance(60_000);
      expect(h.listQueued).toHaveBeenCalledTimes(2);
    }
    expect(h.post).not.toHaveBeenCalled();
  },
);

it.each(['authorization', 'list'])(
  'joins Refresh queue to an automatic retry held at %s',
  async (stage) => {
    const h = fixture();
    h.listQueued.mockResolvedValueOnce(
      json(
        {
          error: { type: 'server_error', code: 'unavailable', message: 'Unavailable', param: null },
        },
        503,
      ),
    );
    function Queue() {
      const queue = useQueuedInputs(h.session, true, false, '', unchangedIdentity);
      return (
        <QueuedInputOutcomes items={queue.outcomes} error={queue.error} onRefresh={queue.refresh} />
      );
    }
    render(<Queue />);
    await advance(0);
    expect(h.listQueued).toHaveBeenCalledOnce();
    const button = screen.getByRole('button', { name: 'Refresh queue' });

    const authorization = deferred<string>();
    const list = deferred<Response>();
    if (stage === 'authorization') h.currentUser.mockReturnValueOnce(authorization.promise);
    else h.listQueued.mockReturnValueOnce(list.promise);
    await advance(4_000);
    expect(h.currentUser).toHaveBeenCalledTimes(2);
    expect(h.listQueued).toHaveBeenCalledTimes(stage === 'authorization' ? 1 : 2);

    fireEvent.click(button);
    await act(async () => {
      authorization.resolve('alice');
      list.resolve(emptyQueue());
    });
    await advance(500);
    expect(h.listQueued).toHaveBeenCalledTimes(2);
    expect(h.currentUser).toHaveBeenCalledTimes(3);
    expect(refreshReviews).toHaveBeenCalledOnce();
    expect(screen.queryByRole('button', { name: 'Refresh queue' })).not.toBeInTheDocument();
    expect(h.post).not.toHaveBeenCalled();
  },
);

it('still starts a fresh list when refresh interrupts command-only work', async () => {
  const h = fixture();
  h.journal.queuedInputs.remember(['cmd_unrelated']);
  const { result } = renderHook(() =>
    useQueuedInputs(h.session, true, true, '', unchangedIdentity),
  );
  const readCommand = vi.spyOn(h.session.responses, 'readCommand');
  readCommand.mockRejectedValueOnce(new ApiError(503, 'Unavailable'));
  const held = deferred<never>();
  readCommand.mockReturnValueOnce(held.promise);
  await advance(0);
  expect(h.listQueued).toHaveBeenCalledOnce();
  await advance(2_000);
  expect(readCommand).toHaveBeenCalledTimes(2);
  expect(h.listQueued).toHaveBeenCalledOnce();

  act(() => result.current.refresh());
  await act(async () => held.reject(new ApiError(503, 'Unavailable')));
  await advance(100);
  expect(h.listQueued).toHaveBeenCalledTimes(2);
});
