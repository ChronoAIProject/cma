import { act, cleanup, renderHook } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError, TimeoutError, type SuggestedReplyReading } from '@cma/client';
import { unavailableClient, type CmaWebClient } from '../api/client';
import { CmaClientProvider } from '../api/context';
import { agentDeliverables } from '../test/agent';
import type { ConversationState } from './conversation';
import { useContextualSuggestions } from './useContextualSuggestions';

const answer: ConversationState = {
  messages: [
    {
      id: 'event:3',
      sequence: 3,
      runId: '1',
      role: 'assistant',
      content: 'SQLite suits this local-only app.',
      status: 'complete',
      finalAnswer: true,
    },
  ],
  latestTurnId: '1',
  cursor: 4,
  toolCalls: [],
  reasoning: [],
  approvals: [],
  plans: [],
  recovery: [],
};
const ready: SuggestedReplyReading = {
  status: 'ready',
  set: {
    id: 'saved-result',
    viewerId: 'owner',
    agentId: 'agent',
    answerId: 'event:3',
    scope: { turn_sequence: 1, answer_sequence: 3 },
    source: { kind: 'generated', version: 'contextual-v1' },
    items: [{ id: 'backup', text: 'Explain SQLite backup options.', rank: 0 }],
  },
};
const running: SuggestedReplyReading = { status: 'running', set: null };
type Read = NonNullable<NonNullable<CmaWebClient['deliverables']>['suggestions']>;

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
  vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms) => {
    const deadline = new AbortController();
    setTimeout(
      () => deadline.abort(new DOMException('The operation timed out', 'TimeoutError')),
      ms,
    );
    return deadline.signal;
  });
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
function foreground() {
  act(() => {
    window.dispatchEvent(new Event('focus'));
    document.dispatchEvent(new Event('visibilitychange'));
  });
}
function mount(read: Read) {
  const client = { ...unavailableClient, deliverables: agentDeliverables({ suggestions: read }) };
  const wrapper = ({ children }: PropsWithChildren) => (
    <CmaClientProvider client={client}>{children}</CmaClientProvider>
  );
  return renderHook(
    ({ conversation, viewer, agent, enabled }) =>
      useContextualSuggestions(conversation, viewer, agent, enabled),
    {
      wrapper,
      initialProps: { conversation: answer, viewer: 'owner', agent: 'agent', enabled: true },
    },
  );
}
const sameScope = { conversation: { ...answer }, viewer: 'owner', agent: 'agent', enabled: true };

it('recovers a ready result after the initial read times out', async () => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const read = vi
    .fn<Read>()
    .mockRejectedValueOnce(new TimeoutError(5000))
    .mockResolvedValueOnce(running)
    .mockResolvedValue(ready);
  const view = mount(read);
  await advance(1000);
  expect(read).toHaveBeenCalledTimes(2);
  expect(view.result.current).toBeUndefined();
  await advance(1500);
  expect(read).toHaveBeenCalledTimes(3);
  expect(view.result.current).toEqual(ready.set);
});

it('keeps the same observer polling past the claim deadline until a delayed ready result', async () => {
  // A completed result is held past its original 70s claim deadline, then
  // published before this observer's independent count and time budgets end.
  const readAt: number[] = [];
  const read = vi.fn<Read>(async () => {
    readAt.push(Date.now());
    return Date.now() === 0
      ? { status: 'pending', set: null }
      : Date.now() < 72_000
        ? running
        : ready;
  });
  const view = mount(read);
  await advance(70_500);
  expect(readAt).toHaveLength(48);
  expect(readAt.at(-1)).toBe(70_500);
  expect(view.result.current).toBeUndefined();
  view.rerender(sameScope);
  foreground();
  await advance(1499);
  expect(read).toHaveBeenCalledTimes(48);
  await advance(1);
  expect(readAt.at(-1)).toBe(72_000);
  expect(read).toHaveBeenCalledTimes(49);
  expect(view.result.current).toEqual(ready.set);
  expect(
    read.mock.calls.every(
      ([agent, scope]) =>
        agent === 'agent' && scope.turn_sequence === 1 && scope.answer_sequence === 3,
    ),
  ).toBe(true);
  view.rerender(sameScope);
  foreground();
  await advance(10_000);
  expect(read).toHaveBeenCalledTimes(49);
  expect(view.result.current).toEqual(ready.set);
  expect(read.mock.calls.every(([, , options]) => options?.signal?.aborted)).toBe(true);
});

it.each(['interrupted', 'timeout'] as const)(
  'stops on durable %s failure despite unchanged scope and foreground hints until recreated',
  async (failure) => {
    const failed: SuggestedReplyReading = {
      status: 'failed',
      set: null,
      observation: {
        elapsed_ms: 70_000,
        failure,
        usage: {
          model: null,
          input_tokens: null,
          cached_input_tokens: null,
          output_tokens: null,
          cost: null,
        },
      },
    };
    const read = vi.fn<Read>().mockResolvedValueOnce(running).mockResolvedValue(failed);
    const view = mount(read);
    await advance(1500);
    expect(read).toHaveBeenCalledTimes(2);
    expect(view.result.current).toBeUndefined();
    view.rerender(sameScope);
    foreground();
    await advance(60_000);
    expect(read).toHaveBeenCalledTimes(2);
    view.unmount();
    const reopened = mount(read);
    await advance(0);
    expect(read).toHaveBeenCalledTimes(3);
    expect(reopened.result.current).toBeUndefined();
    foreground();
    await advance(10_000);
    expect(read).toHaveBeenCalledTimes(3);
  },
);

it('stops at fifty reads even when running could later become ready', async () => {
  // The first retry takes one second, leaving time for an erroneous 51st read
  // before the independent 75s deadline. Either budget must stop observation.
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const read = vi
    .fn<Read>()
    .mockRejectedValueOnce(new TypeError('Synthetic network failure'))
    .mockResolvedValue(running);
  const view = mount(read);
  await advance(72_999);
  expect(read).toHaveBeenCalledTimes(49);
  await advance(1);
  expect(read).toHaveBeenCalledTimes(50);
  const signal = read.mock.lastCall?.[2]?.signal;
  expect(signal?.aborted).toBe(false);
  read.mockResolvedValue(ready);
  view.rerender(sameScope);
  foreground();
  await advance(1500);
  expect(signal?.aborted).toBe(false);
  expect(read).toHaveBeenCalledTimes(50);
  expect(view.result.current).toBeUndefined();
  await advance(60_000);
  expect(signal?.aborted).toBe(true);
  expect(read).toHaveBeenCalledTimes(50);
});

it('aborts at seventy-five seconds and ignores a later completion of an in-flight read', async () => {
  let finish!: (value: SuggestedReplyReading) => void;
  const read = vi.fn<Read>(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const view = mount(read);
  await advance(74_999);
  expect(read).toHaveBeenCalledTimes(1);
  const signal = read.mock.calls[0]?.[2]?.signal;
  expect(signal?.aborted).toBe(false);
  view.rerender(sameScope);
  foreground();
  await advance(1);
  expect(signal?.aborted).toBe(true);
  await act(async () => finish(ready));
  expect(view.result.current).toBeUndefined();
  foreground();
  await advance(10_000);
  expect(read).toHaveBeenCalledTimes(1);
});

it('bounds repeated transport failures without foreground hints bypassing backoff', async () => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const readAt: number[] = [];
  const read = vi.fn<Read>(async () => {
    readAt.push(Date.now());
    throw new TypeError('Synthetic network failure');
  });
  const view = mount(read);
  await advance(0);
  for (let i = 0; i < 75; i += 1) {
    foreground();
    await advance(1000);
  }
  expect(readAt).toEqual([0, 1000, 3000, 7000, 15_000, 31_000, 61_000]);
  expect(read.mock.lastCall?.[2]?.signal?.aborted).toBe(true);
  view.rerender(sameScope);
  foreground();
  await advance(60_000);
  expect(read).toHaveBeenCalledTimes(7);
  expect(view.result.current).toBeUndefined();
});

it.each(['viewer', 'agent', 'answer', 'disabled'] as const)(
  'aborts the replaced %s scope and rejects its late ready result',
  async (change) => {
    let finish!: (value: SuggestedReplyReading) => void;
    const read = vi
      .fn<Read>()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      )
      .mockResolvedValue(running);
    const view = mount(read);
    await advance(0);
    const originalSignal = read.mock.calls[0]?.[2]?.signal;
    view.rerender({
      ...sameScope,
      viewer: change === 'viewer' ? 'next-owner' : 'owner',
      agent: change === 'agent' ? 'next-agent' : 'agent',
      enabled: change !== 'disabled',
      conversation:
        change === 'answer'
          ? {
              ...answer,
              latestTurnId: '5',
              messages: [{ ...answer.messages[0]!, id: 'event:7', sequence: 7, runId: '5' }],
            }
          : answer,
    });
    expect(originalSignal?.aborted).toBe(true);
    await act(async () => finish(ready));
    expect(view.result.current).toBeUndefined();
    await advance(1500);
    expect(read).toHaveBeenCalledTimes(change === 'disabled' ? 1 : 3);
    expect(view.result.current).toBeUndefined();
  },
);

it('stops on a permanent read refusal and leaves the suggestions empty', async () => {
  const read = vi.fn<Read>().mockRejectedValue(new ApiError(403, 'Suggestions denied'));
  const hook = mount(read);
  await advance(1);
  expect(read).toHaveBeenCalledOnce();
  await advance(75_000);
  expect(read).toHaveBeenCalledOnce();
  expect(hook.result.current).toBeUndefined();
});
