import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { json } from './controller.fixture';
import { deferred, entry, reconciliationHarness } from './queuedReconciliation.fixture';
import { useQueuedInputs } from './queuedInputsStatus';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

it('restores both confirmed queue rows before the first queue read returns', async () => {
  const h = reconciliationHarness();
  h.setRows([1, 2]);
  const identity = () => false;
  const first = renderHook(() => useQueuedInputs(h.session, true, true, '0', identity));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(first.result.current.items.map(({ input }) => input)).toEqual(['Message 1', 'Message 2']);
  first.unmount();

  const pendingList = deferred<Response>();
  h.list.mockReturnValue(pendingList.promise);
  const session = h.session.forSnapshotRefresh();
  const resumed = renderHook(() => useQueuedInputs(session, true, true, '0', identity));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(resumed.result.current.items).toMatchObject([
    { responseId: 'resp_1', commandId: 'cmd_1', input: 'Message 1', busy: true },
    { responseId: 'resp_2', commandId: 'cmd_2', input: 'Message 2', busy: true },
  ]);

  await act(async () =>
    pendingList.resolve(
      json({
        object: 'cma.agent.queued_inputs',
        agent_id: 'agt_1',
        data: [{ ...entry(1), command_revision: 8, text: 'Edited message' }, entry(2)],
        next_after: null,
      }),
    ),
  );
  expect(resumed.result.current.items).toMatchObject([
    { responseId: 'resp_1', commandId: 'cmd_1', revision: 8, input: 'Edited message' },
    { responseId: 'resp_2', commandId: 'cmd_2', revision: 7, input: 'Message 2' },
  ]);
  expect(resumed.result.current.items.some(({ busy }) => busy)).toBe(false);
  expect(h.fetch.mock.calls.some(([, request]) => request?.method === 'POST')).toBe(false);
});
