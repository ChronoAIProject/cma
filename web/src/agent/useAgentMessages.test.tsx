import { ApiError, SandboxFundingError } from '@cma/client';
import { act, renderHook } from '@testing-library/react';
import { useSyncExternalStore, type PropsWithChildren } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { fundingRefusal, fundingState } from '../test/sandboxFunding';
import {
  inputService,
  refusal,
  STARTED_AT,
  VIEWER,
  type Answer,
} from './live/inputService.fixture';
import { openLive } from './live/openLive.fixture';
import type { SandboxInputAvailability } from './sandboxInput';
import { useAgentMessages } from './useAgentMessages';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers({ now: STARTED_AT });
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));

/** The owner's page of an open Agent, without its Sandbox read and its message box. */
async function open(funding = fundingState('eligible')) {
  const service = inputService();
  const { live } = openLive(service.connect(), VIEWER);
  const posts = () =>
    service.requests.filter(({ request }) => /^POST .*\/responses$/.test(request));
  const verifyInput = vi.fn<(signal: AbortSignal) => Promise<SandboxInputAvailability>>(
    async () => ({ allowed: true }),
  );
  const setActionError = vi.fn<(message: string | undefined) => void>();
  const view = renderHook(
    ({ suspended, allowed }) => {
      const { state } = useSyncExternalStore(live.subscribe, live.snapshot);
      const inputAvailability = { allowed };
      const page = { live, state, suspended, inputAvailability, verifyInput, setActionError };
      return useAgentMessages(page);
    },
    {
      initialProps: { suspended: false, allowed: true },
      wrapper: ({ children }: PropsWithChildren) => (
        <SandboxFundingContext value={funding}>{children}</SandboxFundingContext>
      ),
    },
  );
  const box = { text: '' };
  view.result.current.attachBox((text) => {
    if (box.text) return false;
    box.text = text;
    return true;
  });
  await settle(1000);
  return {
    ...{ service, live, view, box, posts, verifyInput, setActionError },
    messages: () => view.result.current,
    message: () => live.snapshot().input.messages.at(-1),
  };
}
type Page = Awaited<ReturnType<typeof open>>;

async function send({ messages }: Page, text = 'Hello') {
  let taken = false;
  act(() => {
    taken = messages().send(text);
  });
  await settle();
  return taken;
}

it('asks whether the Sandbox takes a message before each request, also a repeated one', async () => {
  const page = await open();
  const before: number[] = [];
  page.verifyInput.mockImplementation(async () => {
    before.push(page.posts().length);
    return { allowed: true };
  });
  page.service.answers.push({ admitted: false, heard: 'connection lost' });
  await send(page);
  expect(page.message()?.delivery.phase).toBe('unconfirmed');
  await act(() => page.messages().act(page.message()!.id, 'asked'));
  await settle();
  expect(before).toEqual([0, 1]);
  expect(page.posts().map(({ key }) => key)).toEqual(['key-1', 'key-1']);
  expect(page.service.received()).toEqual(['Hello (queued)']);
});

it('says so if the messages that the tab had saved cannot be read', async () => {
  const page = await open();
  expect(await send(page)).toBe(true);
  page.view.unmount();
  const record = Object.keys(sessionStorage).find((key) => key.includes(':messages:'))!;
  sessionStorage.setItem(record, '{');
  const again = await open();
  expect(again.setActionError.mock.calls).toEqual([
    [
      'Messages saved in this browser could not be read. Check the conversation before you send again.',
    ],
  ]);
  expect(again.live.snapshot().input.messages).toEqual([]);
});

it('sends nothing if the Sandbox takes no message, and says why', async () => {
  const page = await open();
  page.verifyInput.mockResolvedValue({ allowed: false, notice: 'Saving progress.' });
  expect(await send(page)).toBe(true);
  expect(page.posts()).toEqual([]);
  expect(page.message()?.delivery).toMatchObject({ phase: 'refused', reason: 'Saving progress.' });
  expect(page.box.text).toBe('Hello');
});

it.each([
  ['the page was suspended', { suspended: true, allowed: true }],
  ['the page has learned that the Sandbox takes none', { suspended: false, allowed: false }],
])('sends nothing if %s while the Sandbox was asked', async (_, props) => {
  const page = await open();
  const proof = deferred<SandboxInputAvailability>();
  page.verifyInput.mockReturnValue(proof.promise);
  await send(page);
  page.view.rerender(props);
  await act(async () => proof.resolve({ allowed: true }));
  await settle();
  expect(page.posts()).toEqual([]);
  expect(page.message()?.delivery).toMatchObject({
    phase: 'refused',
    reason: 'Your message wasn’t sent. Please try again.',
  });
  expect(page.box.text).toBe('Hello');
});

it('sends nothing if the funding was blocked while the Sandbox was asked', async () => {
  let blocked = false;
  const page = await open({ ...fundingState('eligible'), canSpend: () => !blocked });
  const proof = deferred<SandboxInputAvailability>();
  page.verifyInput.mockReturnValue(proof.promise);
  await send(page);
  blocked = true;
  await act(async () => proof.resolve({ allowed: true }));
  await settle();
  expect(page.posts()).toEqual([]);
  expect(page.message()?.delivery).toMatchObject({ phase: 'refused' });
  expect(page.box.text).toBe('Hello');
});

it('sends nothing while the funding is blocked', async () => {
  const page = await open(fundingState('restricted'));
  const onPausedDispatch = vi.fn();
  page.verifyInput.mockResolvedValue({ allowed: true, onPausedDispatch });
  await send(page);
  expect(page.posts()).toEqual([]);
  expect(onPausedDispatch).not.toHaveBeenCalled();
  expect(page.message()?.delivery.phase).toBe('refused');
  expect(page.box.text).toBe('Hello');
});

it('tells the page when the server refuses the funding', async () => {
  const reportRefusal = vi.fn();
  const page = await open({ ...fundingState('eligible'), reportRefusal });
  const body = JSON.stringify({ error: fundingRefusal().funding });
  const headers = { 'content-type': 'application/json' };
  page.service.answers.push({
    admitted: false,
    heard: new Response(body, { status: 402, headers }),
  });
  await send(page);
  expect(reportRefusal).toHaveBeenCalledExactlyOnceWith(expect.any(SandboxFundingError));
  expect(page.service.received()).toEqual([]);
});

const accepted: Answer = { admitted: true, heard: 'receipt' };
it.each([
  ['the server has it', accepted, 'identify'],
  ['it was refused', { admitted: false, heard: refusal(422, 'invalid_response_input') }, 'settle'],
  ['nobody knows', { admitted: false, heard: refusal(503, 'response_unavailable') }, undefined],
] as const)(
  'starts a paused Sandbox with the request, and watches the start until %s',
  async (_, answer, end) => {
    const page = await open();
    const attempt = { identify: vi.fn(), settle: vi.fn() };
    const onPausedDispatch = vi.fn(() => {
      expect(page.posts()).toEqual([]);
      return attempt;
    });
    page.verifyInput.mockResolvedValue({ allowed: true, onPausedDispatch });
    page.service.answers.push(answer);
    await send(page);
    expect(page.posts()).toHaveLength(1);
    expect(onPausedDispatch).toHaveBeenCalledOnce();
    expect(attempt.identify).toHaveBeenCalledTimes(end === 'identify' ? 1 : 0);
    expect(attempt.settle).toHaveBeenCalledTimes(end === 'settle' ? 1 : 0);
  },
);

it('takes a suggested answer only for the last answer of the Agent', async () => {
  const page = await open();
  await send(page, 'Question');
  const [question] = page.service.admitted;
  await act(async () => {
    page.service.start(question!);
    page.service.finish(question!);
  });
  await settle(3000);
  const { state } = page.live.snapshot();
  if (state.status !== 'ready') throw new Error('Expected an open Agent');
  const last = state.conversation.messages.at(-1)!;
  const answer = { turn_sequence: Number(last.runId), answer_sequence: last.sequence! };
  const choose = (answer_sequence: number) =>
    act(async () =>
      page.messages().send('Yes', { kind: 'answer', answer: { ...answer, answer_sequence } }),
    );
  expect(await choose(answer.answer_sequence - 1)).toBe(false);
  expect(page.setActionError).toHaveBeenLastCalledWith(
    'This answer has changed. Use the latest answer or write a new message.',
  );
  expect(page.posts()).toHaveLength(1);
  expect(await choose(answer.answer_sequence)).toBe(true);
  expect(page.setActionError).toHaveBeenLastCalledWith(undefined);
  await settle();
  expect(page.posts().at(-1)!.body).toMatchObject({ input: 'Yes', answer_context: answer });
});

it('leaves a text in the box that is too long or that the browser cannot save', async () => {
  const page = await open();
  expect(await send(page, 'x'.repeat(256 * 1024 + 1))).toBe(false);
  expect(page.setActionError).toHaveBeenLastCalledWith(
    'This message is longer than 256 KB. Shorten it, or attach it as a file.',
  );
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('The quota has been exceeded.', 'QuotaExceededError');
  });
  expect(await send(page)).toBe(false);
  expect(page.setActionError).toHaveBeenLastCalledWith(
    'Nothing was sent, because this browser can’t save it.',
  );
  full.mockRestore();
  expect(page.live.snapshot().input.messages).toEqual([]);
  expect(await send(page)).toBe(true);
  expect(page.service.received()).toEqual(['Hello (queued)']);
});

it('says why a response cannot be interrupted', async () => {
  const page = await open();
  vi.spyOn(page.live, 'interruption').mockRejectedValue(
    new ApiError(409, 'Refused by the fixture', 'capability_unsupported'),
  );
  expect(await act(() => page.messages().interruption({ turn: '1' }))).toBeUndefined();
  expect(page.setActionError).toHaveBeenLastCalledWith(
    'This Agent can’t interrupt the current task. You can queue your message instead.',
  );
});
