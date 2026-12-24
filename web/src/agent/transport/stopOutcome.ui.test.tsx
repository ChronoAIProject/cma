import '../../test/connectedAccounts';
import { act, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { CmaClientProvider } from '../../api/context';
import { binding, harness, item, json, page } from './controller.fixture';
import { controlReceipt, observation } from './controls.fixture';
import { continueV2Stop, recoverV2Control } from './controls';
import { IdentityChangedError } from './identity';
import { agentTransportJournal, clearAgentTransport } from './journal';

type Harness = ReturnType<typeof harness>;

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const body = {
  turn_sequence: 1,
  expected_agent_revision: 10,
  command: { type: 'cancel' },
} as const;
const target = { responseId: binding.response_id, commandId: binding.command_id, turnSequence: 1 };
const absent = () => new Response(null, { status: 404 });
const admitted = () =>
  json({ state: 'admitted', control: controlReceipt(binding.response_id, body) });

function busy(retryAfter: string) {
  const response = json(
    {
      error: { type: 'server_error', code: 'response_control_busy', message: 'Busy', param: null },
    },
    503,
  );
  response.headers.set('Retry-After', retryAfter);
  return response;
}

function active() {
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  // The Agent has moved on since the saved request, so a refused one can be replaced.
  h.observe.mockImplementation(async (responseId) => json(observation(responseId, 1, 12)));
  return h;
}

function surface(h: Harness) {
  function View() {
    const controller = useAgentController(h.client, 'agt_1');
    return (
      <CmaClientProvider client={h.client}>
        <AgentSurface agentId="agt_1" controller={controller} onNavigate={vi.fn()} />
      </CmaClientProvider>
    );
  }
  return render(<View />);
}

const recovery = () =>
  screen.queryByRole('button', {
    name: /^(Check status|Try stopping again|Recover pending request)$/,
  });
const stopping = () =>
  screen.queryAllByRole('status').filter((row) => row.textContent === 'Stopping…').length > 0;
const press = () => act(async () => fireEvent.click(recovery()!));
const posts = (h: Harness) =>
  h.control.mock.calls.map(([responseId, init]) => ({
    responseId,
    key: new Headers(init?.headers).get('Idempotency-Key'),
    body: JSON.parse(String(init?.body)) as unknown,
  }));

type Phase = 'none' | 'pending' | 'sending' | 'refused';

/** The storage of a tab that was closed while its Stop was in this phase. */
function saveStop(phase: Phase, retryAt?: number, responseId = target.responseId) {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  journal.retainControl(
    { key: 'original', responseId, commandId: null, body },
    phase === 'none' ? undefined : target.commandId,
  );
  if (phase === 'none') return;
  const key = Object.keys(sessionStorage).find((name) => name.includes(':stop-recovery:'))!;
  sessionStorage.setItem(
    key,
    JSON.stringify({ sourceCommandId: target.commandId, phase, retryAt: String(retryAt ?? 0) }),
  );
}

it('sends nothing for a takeover while an accepted Stop waits for the reply to end', async () => {
  const h = active();
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  await act(() => view.result.current.interrupt());
  await waitFor(() => expect(view.result.current.stop.phase).toBe('stopping'));
  const { stop } = view.result.current;
  const saved = JSON.stringify(sessionStorage);
  const observed = h.observe.mock.calls.length;
  await act(async () => {
    expect(await view.result.current.interruptForControl!()).toBe('requested');
  });
  expect(h.observe).toHaveBeenCalledTimes(observed);
  expect(h.control).toHaveBeenCalledOnce();
  expect(JSON.stringify(sessionStorage)).toBe(saved);
  expect(view.result.current.stop).toBe(stop);
  expect(view.result.current.pending).toBeUndefined();
  view.unmount();
});

it('keeps the Stop of an Agent while another Agent is open', async () => {
  const h = active();
  const view = renderHook(({ id }) => useAgentController(h.client, id), {
    initialProps: { id: 'agt_1' },
  });
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  await act(() => view.result.current.interrupt());
  await waitFor(() => expect(view.result.current.stop.phase).toBe('stopping'));
  view.rerender({ id: 'agt_2' });
  expect(view.result.current.stop.phase).toBe('unavailable');
  await act(async () => {});
  expect(view.result.current.stop.phase).toBe('unavailable');
  view.rerender({ id: 'agt_1' });
  await waitFor(() => expect(view.result.current.state.status).toBe('ready'));
  expect(view.result.current.stop.phase).toBe('stopping');
  await act(() => view.result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});

it('tells a takeover that the response is over, and asks only once', async () => {
  const h = active();
  h.observe.mockImplementation(async (responseId) =>
    json({ ...observation(responseId, 1, 12), target_active: false }),
  );
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  for (const press of ['first', 'second'])
    await act(async () => {
      expect(await view.result.current.interruptForControl!(), press).toBe('over');
    });
  expect(h.observe).toHaveBeenCalledOnce();
  expect(h.control).not.toHaveBeenCalled();
  view.unmount();
});

it.each(['at once', 'after a wait'])(
  'does not continue the Stop of an earlier response for the running one (%s)',
  async (when) => {
    saveStop('pending', undefined, 'resp_earlier');
    const h = active();
    h.observe.mockImplementation(async (responseId) =>
      json({ ...observation(responseId, 1, 12), target_active: responseId === target.responseId }),
    );
    const view = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(h.streaming).toBe(true));
    await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
    await waitFor(() => expect(h.controlLookup).toHaveBeenCalledOnce());
    await act(async () => {});
    if (when === 'after a wait') {
      vi.useFakeTimers();
      h.currentUser.mockRejectedValueOnce(new ApiError(503, 'Busy', undefined, undefined, 60_000));
      await act(() => view.result.current.interrupt());
      expect(view.result.current.stop).toMatchObject({ phase: 'needs_recovery', action: 'retry' });
      await act(() => h.advanceWithHeartbeats(60_000));
      await act(() => view.result.current.continueStop!('retry'));
    } else await act(() => view.result.current.interrupt());
    // The earlier Stop still has its own step, "Recover pending request".
    expect(view.result.current.actionError).toMatch(/^Recover your pending action before/);
    expect(view.result.current.stop).toEqual({ phase: 'ready' });
    expect(JSON.stringify(sessionStorage)).toContain('resp_earlier');
    expect(h.observe).not.toHaveBeenCalled();
    expect(h.control).not.toHaveBeenCalled();
    view.unmount();
  },
);

describe('a press while the server asked to wait', () => {
  it('tells a takeover that nothing was sent and when to try again', async () => {
    const h = active();
    h.control.mockResolvedValueOnce(busy('60'));
    const view = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
    const stop = async () => {
      await act(async () => {
        await view.result.current.interruptForControl!();
      });
      return view.result.current.stop;
    };
    const waiting = {
      phase: 'needs_recovery',
      withMessage: false,
      action: 'retry',
      retryAt: expect.any(Number),
      waiting: true,
    };
    const first = await stop();
    expect(first).toEqual(waiting);
    const requests = h.fetch.mock.calls.length;
    expect(await stop()).toEqual(first);
    expect(h.fetch).toHaveBeenCalledTimes(requests);
    expect(h.control).toHaveBeenCalledOnce();
    view.unmount();
  });

  it('shows the time left and opens the button when that time has passed', async () => {
    const h = active();
    h.control.mockResolvedValueOnce(busy('60'));
    const view = surface(h);
    await waitFor(() => expect(h.streaming).toBe(true));
    const stop = await screen.findByRole('button', { name: 'Stop response' });
    vi.useFakeTimers();
    await act(async () => fireEvent.click(stop));
    expect(recovery()).toHaveTextContent('Try stopping again');
    expect(recovery()).toBeDisabled();
    expect(
      screen.getByText('The server is busy. You can try stopping again in 60s.'),
    ).toBeVisible();
    await act(() => h.advanceWithHeartbeats(59_000));
    expect(recovery()).toBeDisabled();
    expect(screen.getByText('The server is busy. You can try stopping again in 1s.')).toBeVisible();
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(recovery()).toBeEnabled();
    expect(screen.queryByText(/The server is busy/)).toBeNull();
    expect(screen.getByRole('alert')).toHaveTextContent('You can try stopping again now.');
    expect(h.control).toHaveBeenCalledOnce();
    await press();
    expect(posts(h)[1]).toEqual(posts(h)[0]);
    expect(h.control).toHaveBeenCalledTimes(2);
    expect(stopping()).toBe(true);
    view.unmount();
  });
});

it('never submits from "Check status", and offers a new try once the Stop is not found', async () => {
  const h = active();
  saveStop('sending');
  h.controlLookup.mockRejectedValueOnce(new TypeError('offline'));
  const view = surface(h);
  await waitFor(() => expect(recovery()).toHaveTextContent('Check status'));
  await press();
  expect(h.controlLookup).toHaveBeenCalledTimes(2);
  expect(h.control).not.toHaveBeenCalled();
  expect(recovery()).toHaveTextContent('Try stopping again');
  expect(recovery()).toBeEnabled();
  await press();
  expect(posts(h)).toEqual([{ responseId: target.responseId, key: 'original', body }]);
  expect(stopping()).toBe(true);
  view.unmount();
});

describe('an accepted Stop whose account check fails, with receipt lookup turned off', () => {
  async function acceptedWithoutIdentity() {
    const h = active();
    h.controlLookup.mockImplementation(async () => absent());
    h.control.mockImplementationOnce(async (responseId, init) => {
      h.currentUser.mockRejectedValueOnce(new TypeError('identity offline'));
      return json(controlReceipt(responseId, JSON.parse(String(init?.body))), 202);
    });
    const view = surface(h);
    await waitFor(() => expect(h.streaming).toBe(true));
    const stop = await screen.findByRole('button', { name: 'Stop response' });
    await act(async () => fireEvent.click(stop));
    await waitFor(() => expect(recovery()).toHaveTextContent('Check status'));
    expect(stopping()).toBe(false);
    expect(h.control).toHaveBeenCalledOnce();
    return { h, view };
  }

  it('shows the kept acceptance after the next account check', async () => {
    const { h, view } = await acceptedWithoutIdentity();
    await press();
    expect(stopping()).toBe(true);
    expect(recovery()).toBeNull();
    expect(h.control).toHaveBeenCalledOnce();
    view.unmount();
  });

  it('shows the kept acceptance after a reload, without a press', async () => {
    const { h, view } = await acceptedWithoutIdentity();
    view.unmount();
    const reopened = surface(h);
    await waitFor(() => expect(stopping()).toBe(true));
    expect(recovery()).toBeNull();
    expect(h.control).toHaveBeenCalledOnce();
    reopened.unmount();
  });

  it('repeats the same request when the browser could not keep the acceptance', async () => {
    const write = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (this: Storage, key, value) {
      if (value.includes('"phase":"accepted"'))
        throw new DOMException('Full', 'QuotaExceededError');
      write.call(this, key, value);
    });
    const { h, view } = await acceptedWithoutIdentity();
    await press();
    expect(h.control).toHaveBeenCalledOnce();
    expect(recovery()).toHaveTextContent('Try stopping again');
    await press();
    expect(h.control).toHaveBeenCalledTimes(2);
    expect(posts(h)[1]).toEqual(posts(h)[0]);
    expect(stopping()).toBe(true);
    view.unmount();
  });
});

it.each(['the account changed on the server', 'this tab signed out'] as const)(
  'keeps nothing for the previous owner when %s during the request',
  async (change) => {
    const h = active();
    saveStop('pending');
    const session = (await h.client.agentTransport!.open('agt_1'))!;
    h.control.mockImplementationOnce(async (responseId, init) => {
      if (change === 'this tab signed out') clearAgentTransport(sessionStorage);
      else h.currentUser.mockResolvedValue('bob');
      return json(controlReceipt(responseId, JSON.parse(String(init?.body))), 202);
    });
    await expect(recoverV2Control(session, new AbortController().signal)).rejects.toBeInstanceOf(
      IdentityChangedError,
    );
    expect(h.control).toHaveBeenCalledOnce();
    expect(JSON.stringify(Object.entries(sessionStorage))).not.toMatch(
      /alice|cmd_control|original/,
    );
  },
);

it('sends the same request from a duplicated tab', async () => {
  const h = active();
  h.control.mockRejectedValueOnce(new TypeError('connection closed'));
  const first = surface(h);
  await waitFor(() => expect(h.streaming).toBe(true));
  const stop = await screen.findByRole('button', { name: 'Stop response' });
  await act(async () => fireEvent.click(stop));
  await waitFor(() => expect(recovery()).toHaveTextContent('Try stopping again'));
  // Duplicating a tab copies its session storage. The first tab then goes on by itself.
  const copy = Object.entries({ ...sessionStorage });
  await press();
  first.unmount();
  sessionStorage.clear();
  for (const [key, value] of copy) sessionStorage.setItem(key, value);

  const second = surface(h);
  await waitFor(() => expect(recovery()).toHaveTextContent('Try stopping again'));
  expect(h.control).toHaveBeenCalledTimes(2);
  await press();
  expect(h.control).toHaveBeenCalledTimes(3);
  const [original, ...repeated] = posts(h);
  expect(original!.key).toBeTruthy();
  expect(repeated).toEqual([original, original]);
  second.unmount();
});

const lookups = {
  admitted: async () => admitted(),
  'not admitted': async () => json({ state: 'unknown' }),
  404: async () => absent(),
  'network error': async () => {
    throw new TypeError('offline');
  },
};
type Lookup = keyof typeof lookups;
interface Expected {
  readonly label: 'Check status' | 'Try stopping again';
  readonly outcome: 'accepted' | 'waiting' | 'unconfirmed' | 'error';
  readonly submissions: 0 | 1;
  readonly after?: 'Check status' | 'Try stopping again';
}

function expected(phase: Phase, lookup: Lookup, waiting: boolean): Expected {
  const again = 'Try stopping again';
  if (waiting) return { label: again, outcome: 'waiting', submissions: 0, after: again };
  // A refusal is final, so a new request needs no lookup.
  if (phase === 'refused') return { label: again, outcome: 'accepted', submissions: 1 };
  const label = phase === 'sending' ? 'Check status' : again;
  if (lookup === 'admitted') return { label, outcome: 'accepted', submissions: 0 };
  if (lookup === 'network error') return { label, outcome: 'error', submissions: 0, after: label };
  return phase === 'sending'
    ? { label, outcome: 'unconfirmed', submissions: 0, after: again }
    : { label, outcome: 'accepted', submissions: 1 };
}

// Only an answered request stores a wait, so `none` and `sending` cannot hold one.
const rows = (['none', 'pending', 'sending', 'refused'] as const).flatMap((phase) =>
  (Object.keys(lookups) as Lookup[]).flatMap((lookup) =>
    (phase === 'pending' || phase === 'refused' ? [false, true] : [false]).map(
      (waiting) => [phase, lookup, waiting] as const,
    ),
  ),
);

describe.each(rows)('saved Stop %s, lookup %s, waiting %s', (phase, lookup, waiting) => {
  const want = expected(phase, lookup, waiting);

  it(`ends as ${want.outcome} after ${want.submissions} submissions`, async () => {
    saveStop(phase, waiting ? Date.now() + 60_000 : undefined);
    const h = active();
    h.controlLookup.mockImplementation(lookups[lookup]);
    const session = (await h.client.agentTransport!.open('agt_1'))!;
    const outcome = await continueV2Stop(
      session,
      new AbortController().signal,
      want.label === 'Check status' ? 'check' : 'retry',
    ).then(
      ({ kind }) => kind,
      () => 'error',
    );
    expect(outcome).toBe(want.outcome);
    expect(h.control).toHaveBeenCalledTimes(want.submissions);
  });

  it(`shows "${want.label}", then ${want.after ?? 'the finished state'}`, async () => {
    saveStop(phase, waiting ? Date.now() + 60_000 : undefined);
    const h = active();
    // The check on opening finds nothing out, so the press is what gets tested.
    h.controlLookup.mockRejectedValueOnce(new TypeError('offline'));
    const view = surface(h);
    await waitFor(() => expect(recovery()).toHaveTextContent(want.label));
    expect(h.control).not.toHaveBeenCalled();
    h.controlLookup.mockReset().mockImplementation(lookups[lookup]);

    const requests = h.fetch.mock.calls.length;
    await press();

    expect(h.control).toHaveBeenCalledTimes(want.submissions);
    if (want.submissions === 1) {
      const [sent] = posts(h);
      expect(sent!.responseId).toBe(target.responseId);
      if (phase === 'refused') {
        expect(sent!.key).not.toBe('original');
        expect(sent!.body).toEqual({ ...body, expected_agent_revision: 12 });
      } else expect(sent).toMatchObject({ key: 'original', body });
    }
    if (want.after === undefined) {
      expect(recovery()).toBeNull();
      expect(stopping()).toBe(true);
    } else expect(recovery()).toHaveTextContent(want.after);
    if (waiting) {
      expect(h.fetch).toHaveBeenCalledTimes(requests);
      expect(recovery()).toBeDisabled();
      expect(
        screen.getByText(/^The server is busy\. You can try stopping again in \d+s\.$/),
      ).toBeVisible();
    } else expect(h.fetch.mock.calls.length).toBeGreaterThan(requests);
    view.unmount();
  });
});

it('leaves a failed check to the Stop state of the running reply', async () => {
  saveStop('pending');
  const h = active();
  h.controlLookup.mockRejectedValue(new TypeError('offline'));
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(view.result.current.stop.phase).toBe('needs_recovery'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  const lookups = h.controlLookup.mock.calls.length;
  await act(() => view.result.current.recoverPending!());
  expect(h.controlLookup).toHaveBeenCalledTimes(lookups + 1);
  expect(view.result.current.stop).toMatchObject({ phase: 'needs_recovery', action: 'retry' });
  expect(view.result.current.actionError).toBeUndefined();
  view.unmount();
});

it.each([
  ['waiting', /^The server is busy, so the reply was not stopped\. Try again after /],
  ['unconfirmed', 'We couldn’t confirm the reply stopped. Please try again.'],
] as const)('explains a %s Stop that has no panel of its own', async (kind, text) => {
  // The saved Stop belongs to another reply than the one on screen.
  saveStop('pending', kind === 'waiting' ? Date.now() + 60_000 : undefined, 'resp_earlier');
  const h = active();
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  await waitFor(() => expect(h.controlLookup).toHaveBeenCalledOnce());
  await act(async () => {});
  expect(view.result.current.stop).toEqual({ phase: 'ready' });
  if (kind === 'unconfirmed') {
    // The same page is still sending this Stop.
    const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
    journal.beginStopDispatch(journal.readControl()!);
  }
  await act(() => view.result.current.recoverPending!());
  expect(h.control).not.toHaveBeenCalled();
  if (typeof text === 'string') expect(view.result.current.actionError).toBe(text);
  else expect(view.result.current.actionError).toMatch(text);
  view.unmount();
});
