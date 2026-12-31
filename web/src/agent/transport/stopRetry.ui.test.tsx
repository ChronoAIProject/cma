import '../../test/connectedAccounts';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { CmaClientProvider } from '../../api/context';
import { binding, harness, item, json, page } from './controller.fixture';
import { commandStatus, controlReceipt, observation } from './controls.fixture';
import { deferred } from './load.test.fixture';
import { stopStatusText } from './stopPresentation';
import { agentTransportJournal } from './journal';

const ended = 'The reply is still running.';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function busy(retryAfter = '1') {
  const result = json(
    {
      error: {
        type: 'server_error',
        code: 'response_control_busy',
        message: 'Busy',
        param: null,
      },
    },
    503,
  );
  result.headers.set('Retry-After', retryAfter);
  return result;
}

function fixture(turn = 3) {
  sessionStorage.clear();
  const h = harness();
  const target =
    turn === 1
      ? binding
      : {
          response_id: 'resp_followup',
          command_id: 'cmd_followup',
          turn_sequence: turn,
        };
  const prefix =
    turn === 1
      ? []
      : [
          item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
          item(2, { type: 'turn_completed', turn_sequence: 1 }),
        ];
  h.snapshot.mockImplementation(async () =>
    json(
      page([...prefix, item(turn, { type: 'turn_started', turn_sequence: turn }, target)], turn),
    ),
  );
  h.observe.mockImplementation(async (responseId) =>
    json(observation(responseId, turn, 10, target.command_id)),
  );
  function View() {
    const controller = useAgentController(h.client, 'agt_1');
    return (
      <CmaClientProvider client={h.client}>
        <AgentSurface
          agentId="agt_1"
          controller={controller}

          onNavigate={vi.fn()}
        />
      </CmaClientProvider>
    );
  }
  return { h, target, mount: () => render(<View />) };
}

function status(text: string) {
  return screen.queryAllByRole('status').filter((row) => row.textContent?.startsWith(text));
}

async function clickStop(h: ReturnType<typeof harness>) {
  await waitFor(() => expect(h.streaming).toBe(true));
  const stop = await screen.findByRole('button', { name: 'Stop response' });
  vi.useFakeTimers();
  await act(async () => fireEvent.click(stop));
}

function assertSamePost(h: ReturnType<typeof harness>, responseId: string, turn: number) {
  const posts = h.fetch.mock.calls.filter(
    ([url, init]) => String(url).endsWith('/controls') && init?.method === 'POST',
  );
  expect(posts).toHaveLength(2);
  const [path, init] = posts[0]!;
  const [retryPath, retry] = posts[1]!;
  expect(path).toBe(`/api/v2/agents/agt_1/responses/${responseId}/controls`);
  expect(retryPath).toBe(path);
  expect(retry?.body).toBe(init?.body);
  expect(JSON.parse(String(init?.body))).toMatchObject({
    turn_sequence: turn,
    command: { type: 'cancel' },
  });
  const key = new Headers(init?.headers).get('Idempotency-Key');
  expect(key).toBeTruthy();
  expect(new Headers(retry?.headers).get('Idempotency-Key')).toBe(key);
}

it.each(['replay first', 'receipt first'] as const)(
  'never asks the user to retry a successful Stop (%s)',
  async (order) => {
    const { h, target, mount } = fixture(1);
    const response = deferred<Response>();
    h.control.mockReturnValueOnce(response.promise);
    const view = mount();
    const notices: string[] = [];
    const watcher = new MutationObserver((records) => {
      for (const record of records) {
        for (const node of record.addedNodes) {
          const text = node.textContent ?? '';
          if (
            /Try stopping again|Recover pending request|We can’t confirm this response action/.test(
              text,
            )
          )
            notices.push(text);
        }
      }
    });
    watcher.observe(view.container, { subtree: true, childList: true });
    await clickStop(h);
    const request = h.control.mock.calls[0]![1]!;
    const receipt = controlReceipt(target.response_id, JSON.parse(String(request.body)));
    const acknowledge = () => act(async () => response.resolve(json(receipt, 202)));
    if (order === 'receipt first') await acknowledge();
    await act(async () => h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 }));
    if (order !== 'receipt first') await acknowledge();
    watcher.disconnect();
    expect(notices).toEqual([]);
    expect(h.control).toHaveBeenCalledOnce();
    expect(status('Stopping…')).toHaveLength(0);
    expect(screen.queryByText(/Try stopping again|Recover pending request/)).toBeNull();
    view.unmount();
  },
);

it('keeps a pending Stop on its original reply when a new turn starts before the receipt', async () => {
  const { h, target, mount } = fixture(1);
  const response = deferred<Response>();
  h.control.mockReturnValueOnce(response.promise);
  const view = mount();
  await clickStop(h);
  const banner = within(screen.getByRole('banner'));
  expect(banner.getByText('Stopping')).toBeVisible();
  const [responseId, request] = h.control.mock.calls[0]!;
  expect(responseId).toBe(target.response_id);
  const body = JSON.parse(String(request!.body));
  expect(body).toMatchObject({ turn_sequence: 1, command: { type: 'cancel' } });
  await act(async () => {
    h.durable(2, { type: 'turn_completed', turn_sequence: 1 });
    h.durable(
      3,
      { type: 'turn_started', turn_sequence: 3 },
      { turn_sequence: 3, response_id: 'resp_next', command_id: 'cmd_next' },
    );
  });
  expect(banner.getByText('Working')).toBeVisible();
  expect(status('Stopping…')).toHaveLength(0);
  await act(async () => response.resolve(json(controlReceipt(responseId, body), 202)));
  expect(banner.getByText('Working')).toBeVisible();
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it.each(['admitted', 'unknown'] as const)(
  'checks a restored Stop receipt without resubmitting before offering recovery (%s)',
  async (outcome) => {
    const { h, target, mount } = fixture(1);
    h.control.mockRejectedValueOnce(new TypeError('connection closed'));
    const first = mount();
    await clickStop(h);
    expect(h.control).toHaveBeenCalledOnce();
    const request = h.control.mock.calls[0]![1]!;
    first.unmount();

    const lookup = deferred<Response>();
    h.controlLookup.mockReturnValueOnce(lookup.promise);
    const second = mount();
    await act(async () => {});
    expect(screen.queryByRole('button', { name: 'Try stopping again' })).toBeNull();
    expect(screen.queryByText('Recover pending request')).toBeNull();
    expect(h.controlLookup).toHaveBeenCalledOnce();
    const [responseId, read] = h.controlLookup.mock.calls[0]!;
    expect(responseId).toBe(target.response_id);
    expect(read?.body).toBe(request.body);
    expect(new Headers(read?.headers).get('Idempotency-Key')).toBe(
      new Headers(request.headers).get('Idempotency-Key'),
    );
    const receipt = controlReceipt(target.response_id, JSON.parse(String(request.body)));
    await act(async () =>
      lookup.resolve(
        json(outcome === 'admitted' ? { state: outcome, control: receipt } : { state: outcome }),
      ),
    );
    expect(h.control).toHaveBeenCalledOnce();
    if (outcome === 'admitted') {
      expect(screen.queryByRole('button', { name: 'Try stopping again' })).toBeNull();
      expect(status('Stopping…')).toHaveLength(1);
      await act(async () => h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 }));
      expect(status('Stopping…')).toHaveLength(0);
    } else {
      expect(screen.getByRole('button', { name: 'Try stopping again' })).toBeEnabled();
    }
    expect(h.controlLookup).toHaveBeenCalledOnce();
    second.unmount();
  },
);

it.each(['admitted', 'unknown', 'absent', 'conflict', 'failed delivery'] as const)(
  'checks an uncertain Stop receipt before replaying it in the same press (%s)',
  async (outcome) => {
    const { h, target, mount } = fixture();
    const conflict = () =>
      json(
        {
          error: {
            type: 'invalid_request_error',
            code: 'response_control_conflict',
            message: 'Control conflict',
            param: null,
          },
        },
        409,
      );
    h.control.mockResolvedValueOnce(conflict());
    if (outcome === 'conflict') h.control.mockResolvedValueOnce(conflict());
    const lookupReply = deferred<Response>();
    h.controlLookup.mockReturnValueOnce(lookupReply.promise);
    const view = mount();
    await clickStop(h);
    const retry = () => screen.queryByRole('button', { name: 'Try stopping again' });
    expect(h.controlLookup).toHaveBeenCalledOnce();
    expect(retry()).toBeNull();
    const original = h.control.mock.calls[0]![1]!;
    const admitted = outcome === 'admitted' || outcome === 'failed delivery';
    if (outcome === 'failed delivery') {
      h.command.mockResolvedValueOnce(
        json({
          ...commandStatus(null, 3),
          status: 'failed',
          failure: 'runtime_lost',
          delivery: 'runtime_lost',
        }),
      );
    }
    if (admitted) {
      const control = controlReceipt(target.response_id, JSON.parse(String(original.body)));
      lookupReply.resolve(json({ state: 'admitted', control }));
    } else if (outcome !== 'unknown') {
      lookupReply.resolve(new Response(null, { status: 404 }));
    } else {
      lookupReply.resolve(json({ state: 'unknown' }));
    }
    await act(async () => {});
    expect(h.controlLookup).toHaveBeenCalledOnce();
    const [responseId, lookup] = h.controlLookup.mock.calls[0]!;
    expect(responseId).toBe(target.response_id);
    expect(lookup?.body).toBe(original.body);
    expect(new Headers(lookup?.headers).get('Idempotency-Key')).toBe(
      new Headers(original.headers).get('Idempotency-Key'),
    );
    if (admitted) expect(h.control).toHaveBeenCalledOnce();
    else assertSamePost(h, target.response_id, 3);
    if (outcome === 'conflict') {
      expect(retry()).toBeEnabled();
      await act(() => vi.advanceTimersByTimeAsync(30_000));
      expect(h.control).toHaveBeenCalledTimes(2);
    } else {
      expect(retry()).toBeNull();
      const label =
        outcome === 'failed delivery' ? 'The Stop request could not be delivered.' : 'Stopping…';
      expect(status(label)).toHaveLength(1);
    }
    view.unmount();
  },
);

it('replays the same conflicted Stop on each of five presses', async () => {
  const { h, target, mount } = fixture();
  h.control.mockImplementation(async () =>
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'response_control_conflict',
          message: 'Control conflict',
          param: null,
        },
      },
      409,
    ),
  );
  const view = mount();
  await clickStop(h);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  for (let press = 1; press < 5; press += 1) {
    const recover = screen.getByRole('button', { name: 'Try stopping again' });
    expect(recover).toBeEnabled();
    await act(async () => fireEvent.click(recover));
    await act(() => vi.advanceTimersByTimeAsync(1000));
  }
  await act(() => vi.advanceTimersByTimeAsync(30_000));

  expect(h.controlLookup).toHaveBeenCalledTimes(9);
  expect(h.observe).toHaveBeenCalledTimes(10);
  expect(h.control).toHaveBeenCalledTimes(10);
  const [, original] = h.control.mock.calls[0]!;
  const key = new Headers(original?.headers).get('Idempotency-Key');
  expect(key).toBeTruthy();
  for (const [responseId, request] of h.control.mock.calls) {
    expect(responseId).toBe(target.response_id);
    expect(request?.body).toBe(original?.body);
    expect(new Headers(request?.headers).get('Idempotency-Key')).toBe(key);
  }
  expect(screen.getByRole('button', { name: 'Try stopping again' })).toBeEnabled();
  view.unmount();
});

function stopConflict(code = 'response_control_conflict') {
  return json(
    { error: { type: 'invalid_request_error', code, message: 'Stop refused', param: null } },
    409,
  );
}

it.each(['directly', 'during reconciliation'] as const)(
  'reads the original target after reload when the Stop was refused %s',
  async (how) => {
    const { h, target, mount } = fixture();
    const duringReconciliation = how === 'during reconciliation';
    if (duringReconciliation) h.control.mockResolvedValueOnce(stopConflict());
    h.control.mockResolvedValueOnce(stopConflict('response_control_not_admitted'));
    const revisions = duringReconciliation ? [10, 12] : [10];
    for (const revision of revisions)
      h.observe.mockResolvedValueOnce(
        json(observation(target.response_id, 3, revision, target.command_id)),
      );
    h.observe
      .mockRejectedValueOnce(new TypeError('refresh failed'))
      .mockImplementation(async () =>
        json(observation(target.response_id, 3, 13, target.command_id)),
      );
    const first = mount();
    await clickStop(h);
    expect(h.control).toHaveBeenCalledTimes(revisions.length);
    expect(h.observe).toHaveBeenCalledTimes(revisions.length + 1);
    first.unmount();
    vi.useRealTimers();

    const reopened = mount();
    const retry = await screen.findByRole('button', { name: 'Try stopping again' });
    await act(async () => fireEvent.click(retry));
    expect(h.observe).toHaveBeenCalledTimes(revisions.length + 2);
    expect(h.observe.mock.invocationCallOrder.at(-1)).toBeLessThan(
      h.control.mock.invocationCallOrder.at(-1)!,
    );
    expect(
      h.control.mock.calls.map(
        ([, init]) => JSON.parse(String(init?.body)).expected_agent_revision,
      ),
    ).toEqual(duringReconciliation ? [10, 10, 13] : [10, 13]);
    reopened.unmount();
  },
);

it('can retry a recovered Stop again after a 503 and reload', async () => {
  const { h, target, mount } = fixture();
  const held = deferred<Response>();
  h.control.mockReturnValueOnce(held.promise).mockResolvedValueOnce(busy('30'));
  const first = mount();
  await clickStop(h);
  const inFlight = Object.entries(sessionStorage);
  first.unmount();
  await act(async () => held.resolve(busy('1')));
  for (const [key, value] of inFlight) sessionStorage.setItem(key, value);
  vi.useRealTimers();

  const reopened = mount();
  const retry = await screen.findByRole('button', { name: 'Try stopping again' });
  await act(async () => fireEvent.click(retry));
  expect(h.control).toHaveBeenCalledTimes(2);
  reopened.unmount();

  vi.useFakeTimers();
  const reloaded = mount();
  await act(async () => {});
  expect(screen.getByRole('button', { name: 'Try stopping again' })).toBeDisabled();
  expect(screen.getByText('The server is busy. You can try stopping again in 30s.')).toBeVisible();
  await retryStop();
  expect(h.control).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(h.control).toHaveBeenCalledTimes(2);
  await retryStop();
  expect(h.control).toHaveBeenCalledTimes(3);
  const [, original] = h.control.mock.calls[0]!;
  for (const [responseId, request] of h.control.mock.calls.slice(1)) {
    expect(responseId).toBe(target.response_id);
    expect(request?.body).toBe(original?.body);
    expect(new Headers(request?.headers).get('Idempotency-Key')).toBe(
      new Headers(original?.headers).get('Idempotency-Key'),
    );
  }
  reloaded.unmount();
});

it('can retry after storage refused to record the send', async () => {
  const { h, mount } = fixture();
  const write = Storage.prototype.setItem;
  const storage = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (
    this: Storage,
    key: string,
    value: string,
  ) {
    if (key.includes(':stop-recovery:') && JSON.parse(value).phase === 'sending')
      throw new DOMException('Full', 'QuotaExceededError');
    write.call(this, key, value);
  });
  const first = mount();
  await clickStop(h);
  expect(h.control).not.toHaveBeenCalled();
  first.unmount();
  storage.mockRestore();
  vi.useRealTimers();

  const reopened = mount();
  const retry = await screen.findByRole('button', { name: 'Try stopping again' });
  await act(async () => fireEvent.click(retry));
  expect(h.control).toHaveBeenCalledOnce();
  reopened.unmount();
});

it('keeps the exact request recoverable when a conflict fills browser storage', async () => {
  const { h, target, mount } = fixture();
  const filler = 'quota-fixture';
  h.control.mockImplementationOnce(async () => {
    let stored = 0;
    for (let index = 0; index < sessionStorage.length; index += 1) {
      const key = sessionStorage.key(index)!;
      stored += key.length + sessionStorage.getItem(key)!.length;
    }
    sessionStorage.setItem(filler, 'x'.repeat(5_000_000 - stored - filler.length));
    expect(() => sessionStorage.setItem('over-quota', 'x')).toThrow();
    return stopConflict();
  });
  h.control.mockImplementation(async () => stopConflict());

  const first = mount();
  await clickStop(h);
  first.unmount();
  sessionStorage.removeItem(filler);
  vi.useRealTimers();

  const reopened = mount();
  const action = await screen.findByRole('button', { name: /^(Check status|Try stopping again)$/ });
  await act(async () => fireEvent.click(action));
  expect(h.control).toHaveBeenCalledTimes(4);
  for (const attempt of h.control.mock.calls) {
    const [response, request] = attempt;
    const original = h.control.mock.calls[0]![1]!;
    expect(response).toBe(target.response_id);
    expect(request?.body).toBe(original.body);
    expect(new Headers(request?.headers).get('Idempotency-Key')).toBe(
      new Headers(original.headers).get('Idempotency-Key'),
    );
  }
  expect(screen.getByRole('button', { name: 'Try stopping again' })).toBeEnabled();
  reopened.unmount();
});

it('replaces a refused revision after its refusal could not be stored', async () => {
  const { h, target, mount } = fixture();
  const write = Storage.prototype.setItem;
  const storage = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (
    this: Storage,
    key: string,
    value: string,
  ) {
    if (key.includes(':stop-recovery:') && JSON.parse(value).phase === 'refused')
      throw new DOMException('Write failed', 'QuotaExceededError');
    write.call(this, key, value);
  });
  const refusal = () => stopConflict('response_control_not_admitted');
  h.control.mockResolvedValueOnce(refusal()).mockResolvedValueOnce(refusal());
  h.observe
    .mockResolvedValueOnce(json(observation(target.response_id, 3, 10, target.command_id)))
    .mockImplementation(async () =>
      json(observation(target.response_id, 3, 13, target.command_id)),
    );

  const first = mount();
  await clickStop(h);
  expect(h.control).toHaveBeenCalledOnce();
  first.unmount();
  storage.mockRestore();
  vi.useRealTimers();

  const reopened = mount();
  const retry = await screen.findByRole('button', { name: 'Try stopping again' });
  // Reopening found no receipt and sent nothing.
  expect(h.controlLookup).toHaveBeenCalledOnce();
  expect(h.control).toHaveBeenCalledOnce();
  await act(async () => fireEvent.click(retry));
  expect(h.control).toHaveBeenCalledTimes(3);
  const [original, repeated, replacement] = h.control.mock.calls.map(([responseId, init]) => ({
    responseId,
    key: new Headers(init?.headers).get('Idempotency-Key'),
    revision: JSON.parse(String(init?.body)).expected_agent_revision,
  }));
  expect(repeated).toEqual(original);
  expect(replacement).toMatchObject({ responseId: target.response_id, revision: 13 });
  expect(replacement!.key).not.toBe(original!.key);
  expect(status('Stopping…')).toHaveLength(1);
  reopened.unmount();
});

it('recovers a legacy Stop from its admitted receipt', async () => {
  const { h, target, mount } = fixture();
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const intent = journal.retainControl({
    key: 'legacy-stop',
    responseId: target.response_id,
    commandId: null,
    body: { turn_sequence: 3, expected_agent_revision: 10, command: { type: 'cancel' } },
  });
  h.control.mockImplementation(async () => stopConflict());
  const view = mount();
  const retry = await screen.findByRole('button', { name: 'Try stopping again' });
  await act(async () => fireEvent.click(retry));
  expect(h.control).toHaveBeenCalledTimes(2);
  h.controlLookup.mockResolvedValueOnce(
    json({
      state: 'admitted',
      control: controlReceipt(intent.responseId, intent.body),
    }),
  );
  await retryStop();
  expect(h.control).toHaveBeenCalledTimes(2);
  expect(journal.readControl()?.commandId).toBe('cmd_control');
  expect(screen.queryByRole('button', { name: 'Check status' })).toBeNull();
  view.unmount();
});

async function retryStop() {
  await act(async () =>
    fireEvent.click(screen.getByRole('button', { name: 'Try stopping again' })),
  );
}

it.each([1, 3])(
  'hands a busy turn %i to durable Stop presentation after admission',
  async (turn) => {
    const { h, target, mount } = fixture(turn);
    h.control.mockResolvedValueOnce(busy());
    const view = mount();
    await clickStop(h);
    await act(() => vi.advanceTimersByTimeAsync(999));
    expect(h.control).toHaveBeenCalledOnce();
    await act(() => vi.advanceTimersByTimeAsync(1));
    assertSamePost(h, target.response_id, turn);
    expect(status('Stopping…')).toHaveLength(1);
    expect(screen.queryByRole('button', { name: 'Try stopping again' })).not.toBeInTheDocument();
    await act(async () => h.durable(turn + 1, { type: 'turn_cancelled', turn_sequence: turn }));
    expect(status('Stopping…')).toHaveLength(0);
    expect(screen.queryByText(/Response interrupted/)).not.toBeInTheDocument();
    expect(status(ended)).toHaveLength(0);
    expect(h.control).toHaveBeenCalledTimes(2);
    view.unmount();
  },
);

it('reports ended when Retry-After exceeds the deadline and restores only uncertainty on remount', async () => {
  const { h, mount } = fixture();
  h.control.mockResolvedValueOnce(busy('60'));
  const first = mount();
  await clickStop(h);
  expect(status(ended)).toHaveLength(1);
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(h.control).toHaveBeenCalledOnce();
  first.unmount();
  const second = mount();
  await act(async () => {});
  expect(status(ended)).toHaveLength(1);
  expect(h.control).toHaveBeenCalledOnce();
  await act(async () =>
    fireEvent.click(screen.getByRole('button', { name: 'Try stopping again' })),
  );
  assertSamePost(h, 'resp_followup', 3);
  expect(status('Stopping…')).toHaveLength(1);
  second.unmount();
});

it.each(['admission', 'another busy'] as const)(
  'drops an old Stop stage before %s returns after normal completion',
  async (result) => {
    const { h, mount } = fixture(1);
    const retry = deferred<Response>();
    h.control.mockResolvedValueOnce(busy()).mockReturnValueOnce(retry.promise);
    const view = mount();
    await clickStop(h);
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(h.control).toHaveBeenCalledTimes(2);
    await act(async () => {
      h.durable(2, { type: 'turn_completed', turn_sequence: 1 });
      h.durable(
        3,
        { type: 'turn_started', turn_sequence: 3 },
        {
          response_id: 'resp_followup',
          command_id: 'cmd_followup',
          turn_sequence: 3,
        },
      );
    });
    expect(status('Stopping…')).toHaveLength(0);
    const admitted = json(
      controlReceipt(binding.response_id, JSON.parse(String(h.control.mock.calls[1]![1]?.body))),
      202,
    );
    await act(async () => retry.resolve(result === 'admission' ? admitted : busy()));
    expect(status(ended)).toHaveLength(0);
    expect(status('Stopping…')).toHaveLength(0);
    expect(screen.queryByText(/^Response interrupted/)).not.toBeInTheDocument();
    assertSamePost(h, binding.response_id, 1);
    view.unmount();
  },
);

it('rechecks identity before replaying a busy Stop', async () => {
  const { h, mount } = fixture();
  h.control.mockResolvedValueOnce(busy());
  const view = mount();
  await clickStop(h);
  h.currentUser.mockResolvedValue('other-account');
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(status(ended)).toHaveLength(0);
  expect(h.control).toHaveBeenCalledOnce();
  expect(screen.getByText(/Your sign-in changed/)).toBeVisible();
  view.unmount();
});

it.each([
  ['turn_cancelled', 'lost'],
  ['turn_completed', 'lost'],
  ['turn_cancelled', 'late'],
  ['turn_completed', 'late'],
] as const)(
  'allows the next message immediately after durable %s with a %s Stop receipt',
  async (type, receipt) => {
    const { h, mount } = fixture(1);
    const response = deferred<Response>();
    h.control.mockReturnValueOnce(response.promise);
    const view = mount();
    await clickStop(h);
    expect(h.control).toHaveBeenCalledOnce();
    if (receipt === 'lost')
      await act(async () => response.reject(new TypeError('connection closed')));
    await act(async () => h.durable(2, { type, turn_sequence: 1 }));
    const message = screen.getByRole('textbox', { name: 'Message' });
    fireEvent.change(message, { target: { value: 'Next' } });
    await act(async () => fireEvent.keyDown(message, { key: 'Enter', code: 'Enter' }));
    expect(h.post).toHaveBeenCalledOnce();
    if (receipt === 'late') {
      const body = JSON.parse(String(h.control.mock.calls[0]![1]?.body));
      await act(async () => response.resolve(json(controlReceipt(binding.response_id, body), 202)));
    }
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(screen.queryByText('We can’t confirm this response action')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Recover pending request' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Try stopping again' })).toBeNull();
    expect(screen.queryByText(/CMA had a problem|[Cc]ancelled message/)).toBeNull();
    expect(h.control).toHaveBeenCalledOnce();
    expect(h.post).toHaveBeenCalledOnce();
    view.unmount();
  },
);

it('releases a Stop still checking its target when that reply finishes', async () => {
  const { h, mount } = fixture(1);
  const controls = deferred<Response>();
  h.observe.mockReturnValueOnce(controls.promise);
  const view = mount();
  await clickStop(h);
  expect(h.observe).toHaveBeenCalledOnce();
  await act(async () => h.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
  const message = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(message, { target: { value: 'Next' } });
  await act(async () => fireEvent.keyDown(message, { key: 'Enter', code: 'Enter' }));
  expect(h.post).toHaveBeenCalledOnce();
  await act(async () => controls.resolve(json(observation(binding.response_id))));
  expect(h.control).not.toHaveBeenCalled();
  expect(h.post).toHaveBeenCalledOnce();
  view.unmount();
});

it('releases the next message when the old reply ends during manual Stop recovery', async () => {
  const { h, mount } = fixture(1);
  h.control.mockRejectedValueOnce(new TypeError('connection closed'));
  const lookup = deferred<Response>();
  h.controlLookup.mockReturnValueOnce(lookup.promise);
  const view = mount();
  await clickStop(h);
  await act(async () =>
    fireEvent.click(screen.getByRole('button', { name: 'Try stopping again' })),
  );
  expect(h.controlLookup).toHaveBeenCalledOnce();
  await act(async () => h.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
  const message = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(message, { target: { value: 'Next' } });
  await act(async () => fireEvent.keyDown(message, { key: 'Enter', code: 'Enter' }));
  expect(h.post).toHaveBeenCalledOnce();
  await act(async () => lookup.resolve(json({ state: 'unknown' })));
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.post).toHaveBeenCalledOnce();
  expect(screen.queryByRole('alert')).toBeNull();
  view.unmount();
});

it('qualifies the outcome when the current reply observation cannot be confirmed', () => {
  expect(stopStatusText({ phase: 'needs-recovery', action: 'send' }, false)).toBe(
    'We couldn’t confirm the reply stopped.',
  );
});
