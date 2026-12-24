import { TransportError } from '@cma/client';
import { focusManager, onlineManager, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import { StrictMode, useEffect } from 'react';
import { expect, it, vi } from 'vitest';
import { unavailableClient } from '../../api/client';
import { QueryIdentity } from '../queryIdentity';
import { deferred } from '../testing/deferred.test-support';
import {
  all,
  app,
  App,
  busy,
  detail,
  failure,
  get,
  idle,
  list,
  open,
  owner,
  ownerOf,
  polledList,
  readsOwner,
  setUpReads,
  switchAccount,
  tick,
  type Bot,
} from './read.test-support';
import { defineRead, skip, type ReadSpec, type Skip } from './spec';
import { useRead } from './useRead';
import { useReadCache } from './useReadCache';

const text = defineRead({
  name: 'test.same',
  freshFor: 0,
  read: async () => 'text',
  partOf: 'Text.',
});
const count = defineRead({ name: 'test.same', freshFor: 0, read: async () => 1, partOf: 'Text.' });
const opened = defineRead({ ...ownerOf, name: 'test.opened', freshFor: 'while open' });
const quiet = defineRead({ ...ownerOf, name: 'test.quiet', freshFor: 0, onReturn: false });
const patient = defineRead({
  ...ownerOf,
  name: 'test.patient',
  every: (_value, error) => (error ? 1_000 : false),
  retry: false,
});
const history = defineRead({
  name: 'test.history',
  freshFor: 30_000,
  read: (_client, { id }: { readonly id: string; readonly page: number }) => owner(id),
  partOf: ({ id }) => ({ bot: id }),
});
/** The answer is the time until which it is valid, if it is not empty. */
const access = defineRead({
  ...ownerOf,
  name: 'test.access',
  expires: { after: 55_000, at: (until) => until || null },
});

const useDetail = () => useRead(detail, 'b1');
const useDetailAndList = () => ({ detail: useRead(detail, 'b1'), list: useRead(all, 1) });

setUpReads();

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
  const { result } = open(() => [useRead(text, null), useRead(count, null)]);
  await tick();
  expect(result.current).toMatchObject([{ value: 'text' }, { value: 1 }]);
});

it('reads again when the API client is replaced', async () => {
  const { result, rerender } = open(useDetail);
  await tick();
  app.client = { ...unavailableClient };
  rerender();
  expect(result.current.state).toBe('loading');
  await tick();
  expect(get).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({ state: 'ready', value: idle });
});

it('keeps the value when a refresh fails', async () => {
  const { result } = open(useDetail);
  await tick();
  get.mockRejectedValue(failure(503));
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

it('tells a refresh that the user asked for from one that the app does by itself', async () => {
  const { result } = open(useDetail);
  await tick();
  const background = deferred<Bot>();
  get.mockImplementationOnce(() => background.promise);
  await tick(60_000);
  expect(result.current).toMatchObject({ refreshing: true, refreshRequested: false });
  // The user presses while it runs, and waits for the same request.
  act(() => void result.current.refresh());
  expect(result.current).toMatchObject({ refreshing: true, refreshRequested: true });
  background.resolve(idle);
  await tick();
  expect(result.current).toMatchObject({ refreshing: false, refreshRequested: false });
  expect(get).toHaveBeenCalledTimes(2);

  // Now the app wants to read while the user waits.
  const asked = deferred<Bot>();
  get.mockImplementationOnce(() => asked.promise);
  act(() => void result.current.refresh());
  await tick(60_000);
  expect(result.current).toMatchObject({ refreshing: true, refreshRequested: true });
  asked.resolve(idle);
  await tick();
  expect(result.current).toMatchObject({ refreshing: false, refreshRequested: false });
  expect(get).toHaveBeenCalledTimes(3);
});

it('does not say of another input, or in another component, that the user asked', async () => {
  let id = 'b1';
  const { result, rerender } = open(() => useRead(detail, id));
  const second = open(useDetail);
  await tick();
  get.mockImplementation(() => new Promise(() => undefined));
  act(() => void result.current.refresh());
  await tick();
  expect(result.current).toMatchObject({ refreshRequested: true });
  expect(second.result.current).toMatchObject({ refreshing: true, refreshRequested: false });
  id = 'b2';
  rerender();
  expect(result.current).toMatchObject({ state: 'loading', refreshRequested: false });
});

it('reports a failure when nothing was ever read, and recovers by polling', async () => {
  get.mockRejectedValue(failure(503));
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

it('honours Retry-After across a remount and a refresh by the user', async () => {
  const start = Date.now();
  get.mockRejectedValue(failure(429, 20_000));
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
  get.mockRejectedValue(failure(429));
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
  const switched = switchAccount(rerender);
  late.resolve({ id: 'late', busy: false });
  await switched;
  expect(get.mock.calls[1]?.[1].aborted).toBe(true);
  expect(new Set(seen)).toEqual(new Set(['loading', 'second']));

  seen.length = 0;
  get.mockResolvedValue({ id: 'returned', busy: false });
  await switchAccount(rerender);
  expect(new Set(seen)).toEqual(new Set(['loading', 'returned']));
  expect(app.cache.getQueryCache().getAll()).toHaveLength(1);
});

it('hides reads while the sign-in is being checked, then reads again', async () => {
  const session = new AbortController();
  app.session = session.signal;
  get.mockResolvedValue(busy);
  const { result, rerender } = open(useDetail);
  await tick();
  act(() => session.abort());
  app.verified = false;
  rerender();
  expect(result.current.state).toBe('loading');
  await tick(120_000);
  expect(await act(() => result.current.refresh())).toBe(false);
  expect(get).toHaveBeenCalledOnce();

  Object.assign(app, { session: undefined, verified: true });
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
  ['a refusal', (late: ReturnType<typeof deferred<Bot>>) => late.reject(failure(403))],
])('ignores %s that arrives after the sign-in became uncertain', async (_kind, settle) => {
  const session = new AbortController();
  app.session = session.signal;
  const { result, rerender } = open(useDetailAndList);
  await tick();
  const late = deferred<Bot>();
  get.mockImplementationOnce(() => late.promise);
  act(() => void result.current.detail.refresh());
  await tick();

  act(() => session.abort());
  expect(get.mock.calls[1]?.[1].aborted).toBe(true);
  settle(late);
  app.verified = false;
  rerender();
  await tick();
  expect(result.current).toMatchObject({
    detail: { state: 'loading' },
    list: { state: 'loading' },
  });

  get.mockImplementation(() => new Promise(() => undefined));
  list.mockImplementation(() => new Promise(() => undefined));
  Object.assign(app, { session: undefined, verified: true });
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
      <QueryClientProvider client={app.cache}>
        <QueryIdentity value={authority}>{children}</QueryIdentity>
      </QueryClientProvider>
    ),
  });
  await tick();
  allowed = false;
  late.resolve(idle);
  await tick();
  expect(result.current).not.toHaveProperty('value');
  expect(app.cache.getQueryCache().getAll()[0]?.state.data).toBeUndefined();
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
  expect(await act(() => result.current.refresh())).toBe(false);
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

it('asks again while open only when told to, if the answer counts for as long', async () => {
  const useOpened = () => ({ reading: useRead(opened, 'b1'), reads: useReadCache() });
  const first = open(useOpened);
  await tick(20 * 60_000);
  expect(first.result.current.reading).toMatchObject({ value: 'me', fresh: true });
  const second = open(useOpened);
  expect(second.result.current.reading).toMatchObject({ value: 'me', fresh: true });
  await tick();
  expect(first.result.current.reading).toMatchObject({ fresh: true });
  first.unmount();
  await tick();
  expect(second.result.current.reading).toMatchObject({ value: 'me', fresh: true });
  expect(owner).toHaveBeenCalledOnce();

  owner.mockRejectedValueOnce(failure(400));
  act(() => void second.result.current.reading.refresh());
  await tick();
  expect(second.result.current.reading).toMatchObject({ value: 'me', fresh: false });
  act(() => void second.result.current.reading.refresh());
  await tick();
  expect(second.result.current.reading).toMatchObject({ value: 'me', fresh: true });
  const confirmation = deferred<string>();
  owner.mockImplementationOnce(() => confirmation.promise);
  act(() => second.result.current.reads.accept(opened, 'b1', 'you'));
  await tick();
  expect(second.result.current.reading).toMatchObject({ value: 'you', fresh: false });
  confirmation.resolve('me');
  await tick();
  expect(second.result.current.reading).toMatchObject({ value: 'me', fresh: true });
  expect(owner).toHaveBeenCalledTimes(4);

  second.unmount();
  await tick();
  const third = open(useOpened);
  expect(third.result.current.reading).toMatchObject({ value: 'me', fresh: false });
  await tick();
  expect(third.result.current.reading).toMatchObject({ value: 'me', fresh: true });
  expect(owner).toHaveBeenCalledTimes(5);
});

it('keeps an answer confirmed when one page hands it over to the next', async () => {
  let page = 'first';
  const { result, rerender } = open(() => [
    useRead(opened, page === 'first' ? 'b1' : 'b2'),
    useRead(opened, page === 'first' ? 'b2' : 'b1'),
  ]);
  await tick();
  page = 'second';
  rerender();
  await tick();
  expect(result.current).toMatchObject([{ fresh: true }, { fresh: true }]);
  expect(owner).toHaveBeenCalledTimes(2);
});

it('does not ask when the user or the connection returns, if the read says so', async () => {
  open(() => [useRead(quiet, 'b1'), useRead(polledList, 1)]);
  await tick();
  act(() => focusManager.setFocused(false));
  act(() => focusManager.setFocused(true));
  act(() => onlineManager.setOnline(false));
  act(() => onlineManager.setOnline(true));
  await tick();
  expect(list.mock.calls.length).toBeGreaterThan(1);
  expect(owner).toHaveBeenCalledOnce();
});

it('reads nothing for a skipped input, and starts when there is something to ask', async () => {
  let input: string | Skip = skip;
  const { result, rerender } = open(() => useRead(detail, input));
  await tick(120_000);
  expect(result.current.state).toBe('skipped');
  expect(await act(() => result.current.refresh())).toBe(false);
  expect(get).not.toHaveBeenCalled();
  input = 'b1';
  rerender();
  expect(result.current.state).toBe('loading');
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', value: idle });
  input = skip;
  rerender();
  expect(result.current.state).toBe('skipped');
});

it('lets the last failure decide when to ask next', async () => {
  owner.mockRejectedValueOnce(failure(503));
  open(() => useRead(patient, 'b1'));
  await tick();
  await tick(1_000);
  expect(owner).toHaveBeenCalledTimes(2);
  await tick(60_000);
  expect(owner).toHaveBeenCalledTimes(2);
});

it('hides an answer about access when the server does not confirm it in time', async () => {
  owner.mockResolvedValue('');
  const { result, unmount } = open(() => useRead(access, 'b1'));
  await tick();
  owner.mockRejectedValue(failure(503));
  await tick(54_000);
  expect(result.current).toMatchObject({ state: 'ready', value: '' });
  await tick(1_000);
  expect(result.current).not.toHaveProperty('value');
  await tick(20_000);
  expect(result.current).toMatchObject({ state: 'failed', problem: { error: { status: 503 } } });
  owner.mockResolvedValue('');
  act(() => void result.current.refresh());
  await tick();
  expect(result.current).toMatchObject({ state: 'ready' });

  // Nor does it wait in the cache for somebody to open the page again.
  unmount();
  await tick();
  owner.mockRejectedValue(failure(503));
  const again = open(() => useRead(access, 'b1'));
  expect(again.result.current.state).toBe('loading');
});

it('asks for an answer about access again by the time that the server stated', async () => {
  owner.mockImplementation(async () => new Date(Date.now() + 20_000).toISOString());
  const { result } = open(() => useRead(access, 'b1'));
  await tick();
  await tick(19_000);
  expect(owner).toHaveBeenCalledOnce();
  await tick(1_000);
  expect(owner).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({ state: 'ready', fresh: true });

  owner.mockImplementation(async () => new Date(Date.now() - 1).toISOString());
  await tick(21_000);
  expect(result.current.state).toBe('failed');
});

it.each([
  ['the computer slept', () => vi.setSystemTime(Date.now() + 8 * 3_600_000), 5_000],
  ['the date was set back', () => vi.setSystemTime(Date.now() - 2 * 3_600_000), 30_000],
])('does not call a value fresh for longer because %s', async (_reason, happen, later) => {
  const { result } = open(() => useRead(ownerOf, 'b1'));
  await tick();
  expect(result.current).toMatchObject({ fresh: true });
  happen();
  await tick(later);
  expect(result.current).toMatchObject({ state: 'ready', fresh: false });
});

it('says at once that there is no connection, and reads when it returns', async () => {
  const { result } = open(useDetailAndList);
  await tick();
  onlineManager.setOnline(false);
  let answered: boolean | undefined;
  act(() => void result.current.detail.refresh().then((value) => (answered = value)));
  await tick();
  expect(answered).toBe(false);
  const problem = { error: expect.any(TransportError), retryAt: undefined };
  expect(result.current.detail).toMatchObject({ state: 'ready', fresh: false, problem });
  const first = open(() => useRead(ownerOf, 'b9'));
  await tick();
  expect(first.result.current).toMatchObject({ state: 'failed', problem });
  expect([get, owner].map(({ mock }) => mock.calls.length)).toEqual([1, 0]);

  act(() => onlineManager.setOnline(true));
  await tick();
  expect(result.current.detail).toMatchObject({ fresh: true, problem: undefined });
  expect(first.result.current).toMatchObject({ state: 'ready', value: 'me' });
});

it('does not call a value fresh after an attempt that could not be repeated yet', async () => {
  const { result } = open(useDetail);
  await tick();
  get.mockRejectedValue(new TransportError('lost'));
  act(() => void result.current.refresh());
  await tick();
  onlineManager.setOnline(false);
  await tick(2_000);
  expect(get).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({ fresh: false });
});

it('shows at once how long the server makes it wait, with or without a value', async () => {
  const { result } = open(useDetailAndList);
  await tick();
  get.mockRejectedValue(failure(503, 60_000));
  act(() => void result.current.detail.refresh());
  await tick();
  const problem = { error: { status: 503 }, retryAt: Date.now() + 60_000 - 1 };
  expect(result.current.detail).toMatchObject({ state: 'ready', value: idle, problem });

  owner.mockRejectedValue(failure(503, 60_000));
  const first = open(() => useRead(ownerOf, 'b1'));
  await tick();
  expect(first.result.current).toMatchObject({
    state: 'failed',
    problem: { error: { status: 503 }, retryAt: expect.any(Number) },
  });
  const second = open(() => useRead(ownerOf, 'b1'));
  expect(second.result.current.state).toBe('failed');
  await tick(50_000);
  expect(second.result.current.state).toBe('failed');
  expect([get, owner].map(({ mock }) => mock.calls.length)).toEqual([2, 1]);
});

it('makes every input of an endpoint wait after too many requests', async () => {
  let page = 1;
  const first = open(() => useRead(all, 1));
  const { result, rerender } = open(() => useRead(all, page));
  await tick();
  list.mockRejectedValue(failure(429, 60_000));
  page = 2;
  rerender();
  await tick();
  page = 3;
  rerender();
  await tick(50_000);
  expect(list).toHaveBeenCalledTimes(2);
  expect(result.current).toMatchObject({ state: 'failed', problem: { error: { status: 429 } } });
  // The first page has not asked again, so nothing is wrong with it.
  expect(first.result.current).toMatchObject({ state: 'ready', problem: undefined });
});

it('makes everything about one resource wait together, and nothing else', async () => {
  const useHistory = (id: string, page: number) => useRead(history, { id, page });
  let page = 1;
  const { result, rerender } = open(() => ({
    pages: useHistory('b1', page),
    other: useHistory('b2', 1),
  }));
  await tick();
  owner.mockRejectedValue(failure(503, 60_000));
  page = 2;
  rerender();
  await tick();
  const wait = { error: { status: 503 }, retryAt: expect.any(Number) };
  expect(result.current.pages).toMatchObject({ state: 'failed', problem: wait });
  page = 1;
  rerender();
  await tick();
  expect(result.current.pages).toMatchObject({ state: 'ready', problem: undefined });
  owner.mockResolvedValue('me');
  act(() => void result.current.pages.refresh());
  act(() => void result.current.other.refresh());
  await tick();
  expect(result.current.pages).toMatchObject({ state: 'ready', fresh: false, problem: wait });
  expect(result.current.other).toMatchObject({ state: 'ready', fresh: true });
  expect(owner.mock.calls.map(([id]) => id)).toEqual(['b1', 'b2', 'b1', 'b2']);
  await tick(60_000);
  expect(result.current.pages).toMatchObject({ state: 'ready', fresh: true, problem: undefined });
});

it('sends at most four requests of one endpoint at once', async () => {
  const answers = new Map<string, () => void>();
  owner.mockImplementation(
    (id) => new Promise((resolve) => answers.set(id, () => resolve(`owner of ${id}`))),
  );
  const rows = ['r1', 'r2', 'r3', 'r4', 'r5', 'r6'].map((id) => open(() => useRead(ownerOf, id)));
  const page = open(useDetail);
  await tick();
  const asked = () => owner.mock.calls.map(([id]) => id);
  expect(asked()).toEqual(['r1', 'r2', 'r3', 'r4']);
  expect(page.result.current).toMatchObject({ state: 'ready', value: idle });

  answers.get('r2')?.();
  await tick();
  expect(asked()).toEqual(['r1', 'r2', 'r3', 'r4', 'r5']);
  // A row that disappears makes room, whether its request has been sent or not.
  rows[0]?.unmount();
  await tick();
  expect(asked()).toEqual(['r1', 'r2', 'r3', 'r4', 'r5', 'r6']);
  for (const answer of answers.values()) answer();
  await tick();
  expect(rows.at(-1)?.result.current).toMatchObject({ state: 'ready', value: 'owner of r6' });
});

it('gives the same reading and the same functions while nothing changes', async () => {
  const { result, rerender } = open(() => ({
    detail: useRead(detail, 'b1'),
    list: useRead(all, 1),
    reads: useReadCache(),
  }));
  await tick();
  const before = result.current;
  rerender();
  expect(result.current.detail).toBe(before.detail);
  expect(result.current.list).toBe(before.list);
  expect(result.current.reads).toBe(before.reads);
  act(() => void before.list.refresh());
  await tick();
  expect(list).toHaveBeenCalledTimes(2);
  expect(result.current.list).toMatchObject({ value: ['b1', 'b2'] });
  expect(result.current.list.refresh).toBe(before.list.refresh);
});

it('does not ask in circles when an effect depends on refresh', async () => {
  get.mockImplementation(async (id) => {
    await new Promise((resolve) => setTimeout(resolve, 100));
    return { id, busy: false };
  });
  open(() => {
    const { refresh } = useDetail();
    useEffect(() => void refresh(), [refresh]);
  });
  await tick(10_000);
  expect(get.mock.calls.length).toBeLessThanOrEqual(2);
});

it('does not poll faster for a second component', async () => {
  open(() => useRead(polledList, 1));
  await tick(2_500);
  open(() => useRead(polledList, 1));
  await tick(57_500);
  expect(list.mock.calls.length).toBeLessThanOrEqual(13);
});

it('ends with one value in StrictMode and leaves no request behind', async () => {
  const view = renderHook(useDetail, {
    wrapper: ({ children }) => (
      <StrictMode>
        <App>{children}</App>
      </StrictMode>
    ),
  });
  await tick();
  expect(view.result.current).toMatchObject({ state: 'ready', fresh: true });
  get.mockImplementation(() => new Promise(() => undefined));
  let answered: boolean | undefined;
  act(() => void view.result.current.refresh().then((value) => (answered = value)));
  await tick();
  view.unmount();
  await tick();
  expect(get.mock.lastCall?.[1].aborted).toBe(true);
  expect(answered).toBe(false);
});

// What the types have to reject. The specs only exist, and the hook never runs.
defineRead({
  name: 'test.map',
  partOf: 'Text.',
  freshFor: 0,
  // @ts-expect-error a Map would lose its content in the cache key
  read: async (_client, input: Map<string, string>) => input.size,
});
// @ts-expect-error the read resolves to text, not to a Bot
export const wrong: ReadSpec<string, Bot> = defineRead({
  name: 'test.wrong',
  partOf: 'Text.',
  freshFor: 0,
  read: async (_client, id: string) => id,
});
defineRead({
  ...all,
  // @ts-expect-error a list without a resource is still a list
  without: (ids) => ids.length,
});
// @ts-expect-error a list has to say what happens to refused rows
defineRead({ partOf: 'Text.', name: 'test.rows', freshFor: 0, read: async () => [idle] });
// @ts-expect-error a page of a list has rows too
defineRead({
  partOf: 'Text.',
  name: 'test.page',
  freshFor: 0,
  read: async () => ({ rows: [idle] }),
});
// @ts-expect-error a read has to say what it belongs to
defineRead({ name: 'test.nowhere', freshFor: 0, read: async () => 1 });
const ofBot = (id: string) => ({ bot: id });
// @ts-expect-error a read cannot show a resource and be only a part of it
defineRead({ ...readsOwner, name: 'test.both', about: ofBot, partOf: ofBot });
const ofLostAgent = (id: string) => ({ agent: id, sandbox: undefined });
// @ts-expect-error a resource that is not known has to be written down as such
defineRead({ ...readsOwner, name: 'test.orphan', about: ofLostAgent });
defineRead({
  name: 'test.numbers',
  freshFor: 0,
  read: async () => [1],
  partOf: 'Numbers.',
  without: 'Numbers.',
});
export function useTypeContract(input: string | Skip) {
  const reading = useRead(detail, 'b1');
  // @ts-expect-error a value exists only in the ready state
  void reading.value;
  if (reading.state === 'ready') reading.value satisfies Bot;
  // @ts-expect-error only a read that can be skipped has this state
  void (reading.state === 'skipped');
  void (useRead(detail, input).state === 'skipped');
  // @ts-expect-error the spec decides the input type
  useRead(detail, 1);
  // @ts-expect-error a command result has the type that the spec reads
  useReadCache().accept(detail, 'b1', 'not a Bot');
}
