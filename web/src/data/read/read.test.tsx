import { ApiError } from '@cma/client';
import { focusManager, onlineManager, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { unavailableClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { createQueryClient } from '../queryClient';
import { QueryIdentity, useQueryIdentity } from '../queryIdentity';
import { deferred } from '../testing/deferred.test-support';
import { defineRead, type ReadSpec } from './spec';
import { useRead } from './useRead';
import { useReadCache } from './useReadCache';

interface Bot {
  readonly id: string;
  readonly busy: boolean;
}
const idle: Bot = { id: 'b1', busy: false };
const busy: Bot = { id: 'b1', busy: true };

const get = vi.fn<(id: string, signal: AbortSignal) => Promise<Bot>>();
const owner = vi.fn<(id: string) => Promise<string>>();
const list = vi.fn<(signal: AbortSignal) => Promise<readonly string[]>>();

const detail = defineRead({
  name: 'test.detail',
  freshFor: 30_000,
  read: (_client, id: string, signal) => get(id, signal),
  about: (id) => ({ bot: id }),
  every: (value) => (value?.busy ? 2_000 : 60_000),
});
const ownerOf = defineRead({
  name: 'test.owner',
  freshFor: 30_000,
  read: (_client, id: string) => owner(id),
  about: (id) => ({ bot: id }),
});
const all = defineRead({
  name: 'test.list',
  freshFor: 30_000,
  read: (_client, _input: null, signal) => list(signal),
  without: (ids, refused) => ids.filter((id) => id !== refused.bot),
});

const useDetail = () => useRead(detail, 'b1');
const useDetailAndList = () => ({ detail: useRead(detail, 'b1'), list: useRead(all, null) });
const useEverything = () => ({
  ...useDetailAndList(),
  owner: useRead(ownerOf, 'b1'),
  reads: useReadCache(),
});

let cache = createQueryClient();
let account = { epoch: 0, session: new AbortController(), verified: true };
let web = unavailableClient;

function App({ children }: { readonly children: ReactNode }) {
  const { epoch, session, verified } = account;
  const authority = useQueryIdentity(cache, epoch, session.signal, verified);
  return (
    <QueryClientProvider client={cache}>
      <QueryIdentity value={authority}>
        <CmaReadScope client={web}>{children}</CmaReadScope>
      </QueryIdentity>
    </QueryClientProvider>
  );
}

const open = <T,>(hook: () => T) => renderHook(hook, { wrapper: App });
// One extra millisecond delivers what the last timer in the window told React Query to announce.
const tick = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms + 1));

/** The first act commits the emptied cache. Only then can the new account start to read. */
const switched = async () => {
  await tick();
  await tick();
};

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  cache = createQueryClient();
  account = { epoch: 0, session: new AbortController(), verified: true };
  web = unavailableClient;
  get.mockReset().mockImplementation(async (id) => ({ id, busy: false }));
  owner.mockReset().mockResolvedValue('me');
  list.mockReset().mockResolvedValue(['b1', 'b2']);
});
afterEach(() => {
  focusManager.setFocused(undefined);
  onlineManager.setOnline(true);
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('shares one request between components', async () => {
  const { result } = open(() => [useDetail(), useDetail()]);
  await tick();
  expect(get).toHaveBeenCalledOnce();
  expect(result.current).toMatchObject([
    { state: 'ready', value: idle, fresh: true },
    { state: 'ready', value: idle, fresh: true },
  ]);
});

it('keeps two specs with one name apart', async () => {
  const text = defineRead({ name: 'test.same', freshFor: 0, read: async () => 'text' });
  const count = defineRead({ name: 'test.same', freshFor: 0, read: async () => 1 });
  const { result } = open(() => [useRead(text, null), useRead(count, null)]);
  await tick();
  expect(result.current).toMatchObject([{ value: 'text' }, { value: 1 }]);
});

it('reads again when the API client is replaced', async () => {
  const { result, rerender } = open(useDetail);
  await tick();
  web = { ...unavailableClient };
  rerender();
  expect(result.current.state).toBe('loading');
  await tick();
  expect(get).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({ state: 'ready', value: idle });
});

it('keeps the value when a refresh fails', async () => {
  const { result } = open(useDetail);
  await tick();
  get.mockRejectedValue(new ApiError(503, 'down'));
  let answered: Promise<boolean> | undefined;
  act(() => void (answered = result.current.refresh()));
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', refreshing: true, fresh: false });
  await tick(10_000);
  await expect(answered).resolves.toBe(false);
  expect(result.current).toMatchObject({
    state: 'ready',
    value: idle,
    fresh: false,
    refreshing: false,
    problem: { error: { status: 503 }, retryAt: undefined },
  });
});

it('reports a failure when nothing was ever read, and recovers by polling', async () => {
  get.mockRejectedValue(new ApiError(503, 'down'));
  const { result } = open(useDetail);
  await tick(10_000);
  const failed = { state: 'failed', problem: { error: { status: 503 } } };
  expect(result.current).toMatchObject({ ...failed, refreshing: false });
  const next = deferred<Bot>();
  get.mockImplementationOnce(() => next.promise);
  await tick(60_000);
  expect(result.current).toMatchObject({ ...failed, refreshing: true });
  next.resolve(idle);
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', value: idle });
});

it('does not call a value fresh once reads can no longer confirm it', async () => {
  const { result } = open(useDetail);
  await tick();
  onlineManager.setOnline(false);
  await tick(29_000);
  expect(result.current).toMatchObject({ fresh: true });
  await tick(1_001);
  expect(result.current).toMatchObject({ state: 'ready', value: idle, fresh: false });
  expect(result.current).toMatchObject({ refreshing: false, problem: undefined });
});

it('does not reveal a refused value again when an outage follows', async () => {
  const { result } = open(useDetail);
  await tick();
  get.mockRejectedValueOnce(new ApiError(410, 'gone')).mockRejectedValue(new ApiError(503, 'down'));
  act(() => void result.current.refresh());
  await tick();
  expect(result.current).toMatchObject({ state: 'refused', status: 410 });
  act(() => void result.current.refresh());
  await tick(10_000);
  expect(result.current).toMatchObject({
    state: 'refused',
    status: 410,
    error: { message: 'gone' },
    problem: { error: { message: 'down' } },
  });
});

it('withdraws every read about a refused resource and takes it out of lists', async () => {
  const { result } = open(useEverything);
  await tick();
  get.mockRejectedValue(new ApiError(403, 'no'));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'refused', status: 403 });
  expect(result.current.owner).toMatchObject({ state: 'refused', status: 403 });
  expect(result.current.list).toMatchObject({ state: 'ready', value: ['b2'], fresh: true });
  expect(owner).toHaveBeenCalledOnce();
  expect(list).toHaveBeenCalledOnce();
});

it('does not let a related read already on the wire undo a refusal', async () => {
  const { result } = open(useEverything);
  await tick();
  const before = deferred<string>();
  owner.mockImplementationOnce(() => before.promise);
  act(() => void result.current.owner.refresh());
  await tick();
  get.mockRejectedValue(new ApiError(403, 'no'));
  act(() => void result.current.detail.refresh());
  await tick();
  before.resolve('me');
  await tick();
  expect(result.current.owner).toMatchObject({ state: 'refused', status: 403 });
  expect(result.current.list).toMatchObject({ value: ['b2'] });
});

it('leaves the age and the last failure of a list alone when it takes a resource out', async () => {
  const { result } = open(useDetailAndList);
  await tick();
  list.mockRejectedValue(new ApiError(503, 'down'));
  act(() => void result.current.list.refresh());
  await tick(10_000);
  get.mockRejectedValue(new ApiError(404, 'gone'));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(result.current.list).toMatchObject({
    state: 'ready',
    value: ['b2'],
    fresh: false,
    problem: { error: { status: 503 } },
  });
});

it('does not let a list already on the wire bring a refused resource back', async () => {
  const { result } = open(useDetailAndList);
  await tick();
  const before = deferred<readonly string[]>();
  list.mockImplementationOnce(() => before.promise).mockResolvedValue(['b2']);
  act(() => void result.current.list.refresh());
  await tick();
  get.mockRejectedValue(new ApiError(404, 'gone'));
  act(() => void result.current.detail.refresh());
  await tick();
  before.resolve(['b1', 'b2']);
  await tick();
  expect(list.mock.calls[1]?.[0].aborted).toBe(true);
  expect(list).toHaveBeenCalledTimes(3);
  expect(result.current.list).toMatchObject({ state: 'ready', value: ['b2'] });
});

it('stops a poll when the resource is refused, tells the page, and keeps checking', async () => {
  get.mockResolvedValue(busy);
  const { result } = open(useDetailAndList);
  await tick();
  get.mockRejectedValue(new ApiError(403, 'no'));
  await tick(2_000);
  expect(result.current.detail).toMatchObject({ state: 'refused', status: 403 });
  expect(result.current.list).toMatchObject({ value: ['b2'] });

  // A slow list is not restarted each time the poll is refused once more.
  const slow = deferred<readonly string[]>();
  list.mockImplementation(() => slow.promise);
  act(() => void result.current.list.refresh());
  await tick(120_000);
  expect(get).toHaveBeenCalledTimes(4);
  expect(list).toHaveBeenCalledTimes(2);

  get.mockResolvedValue(idle);
  await tick(60_000);
  expect(result.current.detail).toMatchObject({ state: 'ready', value: idle });
});

it('checks related reads and lists again when access returns', async () => {
  const { result } = open(useEverything);
  await tick();
  get.mockRejectedValueOnce(new ApiError(403, 'no'));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(result.current.owner.state).toBe('refused');
  act(() => void result.current.detail.refresh());
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'ready', value: idle });
  expect(result.current.owner).toMatchObject({ state: 'ready', value: 'me' });
  expect(result.current.list).toMatchObject({ state: 'ready', value: ['b1', 'b2'] });
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([3, 2, 2]);
});

it('honours Retry-After across a remount and a refresh by the user', async () => {
  const start = Date.now();
  get.mockRejectedValue(new ApiError(429, 'slow', undefined, undefined, 20_000));
  const first = open(useDetail);
  await tick(65_000);
  expect(get).toHaveBeenCalledTimes(4);
  expect(first.result.current).toMatchObject({
    state: 'failed',
    problem: { error: { status: 429 }, retryAt: start + 80_000 },
  });
  first.unmount();
  get.mockResolvedValue(idle);
  const second = open(useDetail);
  act(() => void second.result.current.refresh());
  await tick(14_000);
  expect(get).toHaveBeenCalledTimes(4);
  await tick(1_000);
  expect(get).toHaveBeenCalledTimes(5);
  expect(second.result.current).toMatchObject({ state: 'ready', problem: undefined });
});

it('names no time when the server did not', async () => {
  get.mockRejectedValue(new ApiError(429, 'slow'));
  const { result } = open(useDetail);
  await tick(10_000);
  expect(result.current).toMatchObject({ state: 'failed', problem: { retryAt: undefined } });
});

it('never shows one account what another account read', async () => {
  const seen: string[] = [];
  const { result, rerender } = open(() => {
    const reading = useDetail();
    seen.push(reading.state === 'ready' ? reading.value.id : reading.state);
    return reading;
  });
  get.mockResolvedValueOnce({ id: 'first', busy: false });
  await tick();
  const late = deferred<Bot>();
  get.mockImplementationOnce(() => late.promise);
  act(() => void result.current.refresh());
  await tick();
  expect(seen.at(-1)).toBe('first');

  seen.length = 0;
  get.mockResolvedValue({ id: 'second', busy: false });
  account = { ...account, epoch: 1, session: new AbortController() };
  rerender();
  late.resolve({ id: 'late', busy: false });
  await switched();
  expect(get.mock.calls[1]?.[1].aborted).toBe(true);
  expect(new Set(seen)).toEqual(new Set(['loading', 'second']));

  seen.length = 0;
  get.mockResolvedValue({ id: 'returned', busy: false });
  account = { ...account, epoch: 2, session: new AbortController() };
  rerender();
  await switched();
  expect(new Set(seen)).toEqual(new Set(['loading', 'returned']));
  expect(cache.getQueryCache().getAll()).toHaveLength(1);
});

it('hides reads while the sign-in is being checked, then reads again', async () => {
  get.mockResolvedValue(busy);
  const { result, rerender } = open(useDetail);
  await tick();
  act(() => account.session.abort());
  account = { ...account, verified: false };
  rerender();
  expect(result.current.state).toBe('loading');
  await tick(120_000);
  await expect(result.current.refresh()).resolves.toBe(false);
  expect(get).toHaveBeenCalledOnce();

  account = { ...account, session: new AbortController(), verified: true };
  rerender();
  await tick();
  expect(get).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({ state: 'ready', value: busy });
});

it.each([
  [
    'an answer',
    (late: ReturnType<typeof deferred<Bot>>) => late.resolve({ id: 'late', busy: false }),
  ],
  ['a refusal', (late: ReturnType<typeof deferred<Bot>>) => late.reject(new ApiError(403, 'no'))],
])('ignores %s that arrives after the sign-in became uncertain', async (_kind, settle) => {
  const { result, rerender } = open(useDetailAndList);
  await tick();
  const late = deferred<Bot>();
  get.mockImplementationOnce(() => late.promise);
  act(() => void result.current.detail.refresh());
  await tick();

  act(() => account.session.abort());
  expect(get.mock.calls[1]?.[1].aborted).toBe(true);
  settle(late);
  account = { ...account, verified: false };
  rerender();
  await tick();
  expect(result.current).toMatchObject({
    detail: { state: 'loading' },
    list: { state: 'loading' },
  });

  get.mockImplementation(() => new Promise(() => undefined));
  list.mockImplementation(() => new Promise(() => undefined));
  account = { ...account, session: new AbortController(), verified: true };
  rerender();
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'ready', value: idle, fresh: false });
  expect(result.current.list).toMatchObject({ value: ['b1', 'b2'], fresh: false });
});

it('checks the authority itself before it stores an answer', async () => {
  // This authority does not cancel the queries when it is withdrawn.
  let allowed = true;
  const authority = { epoch: 0, ready: true, canRead: () => allowed };
  const late = deferred<Bot>();
  get.mockImplementationOnce(() => late.promise);
  const { result } = renderHook(useDetail, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={cache}>
        <QueryIdentity value={authority}>{children}</QueryIdentity>
      </QueryClientProvider>
    ),
  });
  await tick();
  allowed = false;
  late.resolve(idle);
  await tick();
  expect(result.current).not.toHaveProperty('value');
  expect(cache.getQueryCache().getAll()[0]?.state.data).toBeUndefined();
});

it('polls as often as the value asks, and not while the tab is hidden', async () => {
  get.mockResolvedValue(busy);
  const { result } = open(useDetail);
  await tick();
  await tick(4_000);
  expect(get).toHaveBeenCalledTimes(3);

  const onTheWire = deferred<Bot>();
  get.mockImplementationOnce(() => onTheWire.promise);
  await tick(2_000);
  expect(get).toHaveBeenCalledTimes(4);
  act(() => focusManager.setFocused(false));
  await tick(1_000);
  expect(get.mock.calls[3]?.[1].aborted).toBe(false);
  onTheWire.resolve({ id: 'hidden', busy: true });
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', value: { id: 'hidden' } });
  await tick(60_000);
  await expect(result.current.refresh()).resolves.toBe(false);
  expect(get).toHaveBeenCalledTimes(4);

  act(() => focusManager.setFocused(true));
  await tick();
  expect(get).toHaveBeenCalledTimes(5);
});

it('cancels a request when the last component that needs it goes away', async () => {
  const late = deferred<Bot>();
  get.mockImplementationOnce(() => late.promise);
  const first = open(useDetail);
  const second = open(useDetail);
  await tick();
  first.unmount();
  expect(get.mock.calls[0]?.[1].aborted).toBe(false);
  second.unmount();
  expect(get.mock.calls[0]?.[1].aborted).toBe(true);
  late.resolve({ id: 'late', busy: false });
  await tick();

  const { result } = open(useDetail);
  expect(result.current.state).toBe('loading');
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', value: idle });
});

it('shows a command result at once and discards answers from before it', async () => {
  const { result } = open(useEverything);
  await tick();
  const before = deferred<Bot>();
  const after = deferred<Bot>();
  get.mockImplementationOnce(() => before.promise).mockImplementationOnce(() => after.promise);
  act(() => void result.current.detail.refresh());
  await tick();
  act(() => result.current.reads.accept(detail, 'b1', busy));
  await tick();
  expect(get.mock.calls[1]?.[1].aborted).toBe(true);
  before.resolve(idle);
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'ready', value: busy, fresh: false });
  after.resolve(busy);
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'ready', value: busy, fresh: true });
  expect(owner).toHaveBeenCalledOnce();
});

it('does not let a command result replace a refusal', async () => {
  get.mockRejectedValueOnce(new ApiError(403, 'no'));
  const { result } = open(useEverything);
  await tick();
  get.mockImplementation(() => new Promise(() => undefined));
  act(() => result.current.reads.accept(detail, 'b1', busy));
  await tick();
  expect(get).toHaveBeenCalledTimes(2);
  expect(result.current.detail).toMatchObject({ state: 'refused', status: 403 });
});

it('ignores a command result that arrives while the sign-in is uncertain', async () => {
  const { result, rerender } = open(useEverything);
  await tick();
  const { accept } = result.current.reads;
  act(() => account.session.abort());
  act(() => accept(detail, 'b1', busy));
  get.mockImplementation(() => new Promise(() => undefined));
  account = { ...account, session: new AbortController() };
  rerender();
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'ready', value: idle, fresh: false });
});

it('refreshes every input of a spec, including a first read still on the wire', async () => {
  const before = deferred<Bot>();
  get.mockImplementationOnce(() => before.promise);
  const { result } = open(() => ({
    one: useRead(detail, 'b1'),
    two: useRead(detail, 'b2'),
    other: useRead(ownerOf, 'b1'),
    reads: useReadCache(),
  }));
  await tick();
  act(() => result.current.reads.refresh(detail));
  await tick();
  before.resolve({ id: 'old', busy: false });
  await tick();
  expect(get.mock.calls.map(([id]) => id)).toEqual(['b1', 'b2', 'b1', 'b2']);
  expect(result.current.one).toMatchObject({ value: { id: 'b1' }, fresh: true });
  expect(owner).toHaveBeenCalledOnce();
});

// Compiled with the rest of the sources, never run.
export function useTypeContract() {
  const reading = useRead(detail, 'b1');
  // @ts-expect-error a value exists only in the ready state
  void reading.value;
  if (reading.state === 'ready') reading.value satisfies Bot;
  // @ts-expect-error the spec decides the input type
  useRead(detail, 1);
  defineRead({
    name: 'test.map',
    freshFor: 0,
    // @ts-expect-error a Map would lose its content in the cache key
    read: async (_client, input: Map<string, string>) => input.size,
  });
  // @ts-expect-error the read resolves to text, not to a Bot
  const wrong: ReadSpec<string, Bot> = defineRead({
    name: 'test.wrong',
    freshFor: 0,
    read: async (_client, id: string) => id,
  });
  void wrong;
  defineRead({
    name: 'test.list',
    freshFor: 0,
    read: (_client, _input: null, signal) => list(signal),
    // @ts-expect-error a list without a resource is still a list
    without: (ids) => ids.length,
  });
  // @ts-expect-error a command result has the type that the spec reads
  useReadCache().accept(detail, 'b1', 'not a Bot');
}
