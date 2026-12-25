import { act, fireEvent, renderHook, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { bubbles, optimisticSetup, setup } from '../AgentSurface.optimistic.fixture';
import { ApiError } from '@cma/client';
import { useAgentController } from '../controller';
import { binding, cursor, harness, interruptWith, item, json, page } from './controller.fixture';
import {
  commandStatus,
  controlReceipt,
  interruptionReceipt,
  observation,
  queuedStatus,
} from './controls.fixture';
import { deferred } from './load.test.fixture';

optimisticSetup();
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

function originalReply(h: ReturnType<typeof harness>) {
  const original = { ...binding, response_id: 'resp_original', command_id: 'cmd_original' };
  h.observe.mockResolvedValueOnce(
    json(observation(original.response_id, 1, 10, original.command_id)),
  );
  return original;
}

async function active() {
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  const queued = queuedStatus();
  h.control.mockImplementation(async (id, init) =>
    json({ ...controlReceipt(id, JSON.parse(String(init?.body))), control: queued }, 202),
  );
  h.interrupt.mockImplementation(async (id, init) =>
    json({ ...interruptionReceipt(id, JSON.parse(String(init?.body))), control: queued }, 202),
  );
  const status = deferred<Response>();
  h.command.mockReturnValue(status.promise);
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  return { h, view, status };
}

async function disconnect(h: ReturnType<typeof harness>) {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(1);
  // Four clean closes at the same cursor. The next regular reconnect is due in 2.5 s.
  for (const wait of [500, 1000, 2000, 0]) {
    await act(async () => h.end());
    await advance(wait);
  }
  expect(h.streaming).toBe(false);
}

async function disconnected() {
  const fixture = await active();
  await disconnect(fixture.h);
  return fixture;
}

it.each(['Stop', 'Interrupt + Send'])(
  '%s resumes cleanly disconnected replay at admission while command status is pending',
  async (action) => {
    const { h, view, status } = await disconnected();
    const accepted = vi.fn();
    if (action === 'Stop') await act(() => view.result.current.interrupt());
    else
      await act(async () => {
        await interruptWith(view.result.current.messages, 'Follow up', accepted);
        await advance(0);
      });
    expect(h.control).toHaveBeenCalledTimes(action === 'Stop' ? 1 : 0);
    expect(h.interrupt).toHaveBeenCalledTimes(action === 'Stop' ? 0 : 1);
    expect(accepted).toHaveBeenCalledTimes(action === 'Stop' ? 0 : 1);
    expect(view.result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
    // Count from the receipt until the original cursor can receive its terminal frame.
    let waited = 0;
    await advance(0);
    while (!h.streaming && waited < 4000) {
      await advance(250);
      waited += 250;
    }
    expect(h.streaming).toBe(true);
    expect(
      String(h.fetch.mock.calls.filter(([url]) => String(url).includes('/events?')).at(-1)?.[0]),
    ).toContain(cursor(1));
    await act(async () => h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 }));
    expect(view.result.current.state).toMatchObject({
      conversation: { activeRunId: undefined, turnOutcomes: { '1': 'interrupted' } },
    });
    await act(async () => status.resolve(json(commandStatus(null, 1, true))));
    expect(h.post).not.toHaveBeenCalled();
    view.unmount();
    expect(waited).toBe(0);
  },
);

it('keeps the regular reconnect deadline if the early tail closes without progress', async () => {
  const { h, view } = await disconnected();
  await act(() => view.result.current.interrupt());
  await advance(0);
  expect(h.streaming).toBe(true);
  await act(async () => h.end());
  await advance(2499);
  expect(h.streaming).toBe(false);
  await advance(1);
  expect(h.streaming).toBe(true);
  expect(view.result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it('uses the paired completion if the healthy tail closes after admission', async () => {
  const { h, view, status } = await active();
  vi.useFakeTimers();
  await act(async () => {
    await interruptWith(view.result.current.messages, 'Follow up');
    await advance(0);
  });
  expect(h.cancel).not.toHaveBeenCalled();
  await act(async () => h.end());
  expect(h.streaming).toBe(false);
  await act(async () => status.resolve(json(commandStatus(null, 1, true))));
  await advance(0);
  expect(h.streaming).toBe(true);
  expect(view.result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  expect(h.interrupt).toHaveBeenCalledOnce();
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it.each([429, 503])('respects Retry-After when the early read gets HTTP %i', async (status) => {
  const { h, view } = await disconnected();
  const state = view.result.current.state;
  if (state.status !== 'ready' || !state.v2) throw new Error('Transport did not open');
  const reads = vi
    .spyOn(state.v2.events, 'events')
    .mockRejectedValueOnce(new ApiError(status, 'Busy', undefined, undefined, 8000));
  await act(() => view.result.current.interrupt());
  await advance(7999);
  expect(reads).toHaveBeenCalledOnce();
  expect(h.streaming).toBe(false);
  await advance(30000);
  expect(reads).toHaveBeenCalledTimes(2);
  expect(h.streaming).toBe(true);
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it.each(['Queue', 'Interrupt'] as const)(
  'sends one ordinary successor after Stop admission in %s mode before the old terminal',
  async (mode) => {
    const { h, view, field } = await setup();
    const button = (name: string) => screen.getByRole('button', { name });
    const type = (value: string) => fireEvent.change(field, { target: { value } });
    const original = originalReply(h);
    type('');
    await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, original));
    if (mode === 'Interrupt') {
      fireEvent.click(button('Steering mode: Queue'));
      fireEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
    }
    const admission = deferred<Response>();
    const status = deferred<Response>();
    h.control.mockReturnValue(admission.promise);
    h.command.mockReturnValue(status.promise);
    await act(async () => fireEvent.click(button('Stop response')));
    expect(h.control).toHaveBeenCalledOnce();
    type('Continue here');
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(h.post).not.toHaveBeenCalled();
    expect(h.interrupt).not.toHaveBeenCalled();
    const [id, request] = h.control.mock.calls[0]!;
    const control = controlReceipt(id, JSON.parse(String(request?.body)));
    await act(async () =>
      admission.resolve(json({ ...control, control: commandStatus(null) }, 202)),
    );
    expect(field).toHaveValue('Continue here');
    expect(h.command).toHaveBeenCalledOnce();
    expect(h.post).not.toHaveBeenCalled();
    const send = button('Send message');
    expect(send).toBeEnabled();
    await act(async () =>
      mode === 'Queue' ? fireEvent.click(send) : fireEvent.keyDown(field, { key: 'Enter' }),
    );
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(h.post).toHaveBeenCalledOnce();
    expect(JSON.parse(String(h.post.mock.calls[0]![0]?.body)).input).toBe('Continue here');
    expect(button('Stopping response')).toBeDisabled();
    type('Next draft');
    await act(async () => {
      h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 });
      h.durable(3, { type: 'turn_started', turn_sequence: 3 }, { ...binding, turn_sequence: 3 });
      h.durable(
        4,
        { type: 'message', role: 'user', content: 'Continue here' },
        null,
        binding.command_id,
      );
      status.resolve(json(commandStatus(null, 1, true)));
    });
    expect(field).toHaveValue('Next draft');
    expect(button(mode === 'Queue' ? 'Queue message' : 'Interrupt with message')).toBeEnabled();
    expect(bubbles('Continue here')).toHaveLength(1);
    expect(h.control).toHaveBeenCalledOnce();
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(h.post).toHaveBeenCalledOnce();
    view.unmount();
  },
);

it('restores the selected mode without sending the draft when Stop delivery fails', async () => {
  const { h, view, field } = await setup();
  const button = (name: string) => screen.getByRole('button', { name });
  fireEvent.change(field, { target: { value: '' } });
  await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  fireEvent.click(button('Steering mode: Queue'));
  fireEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
  const status = deferred<Response>();
  h.command.mockReturnValue(status.promise);
  await act(async () => fireEvent.click(button('Stop response')));
  fireEvent.change(field, { target: { value: 'Review before sending' } });
  expect(button('Send message')).toBeEnabled();
  await act(async () =>
    status.resolve(
      json({
        ...commandStatus(null),
        status: 'failed',
        failure: 'runtime_lost',
        delivery: 'runtime_lost',
      }),
    ),
  );
  expect(button('Interrupt with message')).toBeEnabled();
  expect(field).toHaveValue('Review before sending');
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.post).not.toHaveBeenCalled();
  expect(h.interrupt).not.toHaveBeenCalled();
  view.unmount();
});

it.each(['Stop', 'Interrupt + Send'])(
  '%s preserves the next draft and submits one successor through the composer',
  async (action) => {
    const { h, view, field } = await setup();
    const button = (name: string) => screen.getByRole('button', { name });
    const type = (value: string) => fireEvent.change(field, { target: { value } });
    const next = 'One successor';
    type('');
    const original = originalReply(h);
    await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, original));
    if (action !== 'Stop') {
      fireEvent.click(button('Steering mode: Queue'));
      fireEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
      type(next);
    }
    await disconnect(h);
    const status = deferred<Response>();
    h.command.mockReturnValue(status.promise);
    await act(async () =>
      fireEvent.click(button(action === 'Stop' ? 'Stop response' : 'Interrupt with message')),
    );
    await advance(0);
    expect(h.streaming).toBe(true);
    expect(screen.queryByRole('button', { name: 'Send message' })).not.toBeInTheDocument();
    type(action === 'Stop' ? next : 'Another draft');
    await act(async () => h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 }));
    expect(button('Send message')).toBeEnabled();
    if (action === 'Stop') {
      await act(async () => fireEvent.click(button('Send message')));
      type('Another draft');
    }
    expect(bubbles(next)).toHaveLength(1);
    const successor =
      action === 'Stop'
        ? binding
        : {
            response_id: 'resp_interrupted_next',
            command_id: 'cmd_interrupted_next',
          };
    await act(async () => {
      h.durable(3, { type: 'turn_started', turn_sequence: 3 }, { ...successor, turn_sequence: 3 });
      h.durable(4, { type: 'message', role: 'user', content: next }, null, successor.command_id);
      h.durable(5, { type: 'turn_completed', turn_sequence: 3 });
      status.resolve(json(commandStatus(null, 1, true)));
    });
    expect(field).toHaveValue('Another draft');
    expect(bubbles(next)).toHaveLength(1);
    expect(h.control).toHaveBeenCalledTimes(action === 'Stop' ? 1 : 0);
    expect(h.post).toHaveBeenCalledTimes(action === 'Stop' ? 1 : 0);
    expect(h.interrupt).toHaveBeenCalledTimes(action === 'Stop' ? 0 : 1);
    view.unmount();
  },
);
