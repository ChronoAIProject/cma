import { focusManager, onlineManager } from '@tanstack/react-query';
import { act } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../testing/deferred.test-support';
import { definePages, PageExpired, type Page } from './pages';
import {
  app,
  detail,
  failure,
  get,
  open,
  setUpReads,
  switchAccount,
  tick,
} from './read.test-support';
import { skip } from './spec';
import { useRead } from './useRead';
import { useReadPages } from './useReadPages';

interface Bot {
  readonly id: string;
  readonly name?: string;
}
const page = (next: string | undefined, ...ids: string[]): Page<Bot> => ({
  items: ids.map((id) => ({ id })),
  next,
});

const list = vi.fn<(cursor: string | undefined, signal: AbortSignal) => Promise<Page<Bot>>>();
const bots = definePages({
  name: 'test.pages',
  freshFor: 30_000,
  read: (_client, _input: string, cursor, signal) => list(cursor, signal),
  id: ({ id }) => id,
  itemAbout: ({ id }) => ({ bot: id }),
  retry: false,
});

const useList = () => useReadPages(bots, 'mine');
const useListAndDetail = () => ({ list: useList(), detail: useRead(detail, 'b2') });

type List = ReturnType<typeof useList>;
const ids = (reading: List) =>
  reading.state === 'ready' ? reading.value.items.map(({ id }) => id) : reading.state;
const cursors = () => list.mock.calls.map(([cursor]) => cursor);

/** Opens the list and loads its second and last page. */
async function openBothPages() {
  const hook = open(useList);
  await tick();
  act(() => void hook.result.current.more?.load());
  await tick();
  expect(ids(hook.result.current)).toEqual(['b1', 'b2', 'b3']);
  return hook;
}

setUpReads();
beforeEach(() => {
  list
    .mockReset()
    .mockImplementation(async (cursor) =>
      cursor === undefined ? page('second', 'b1', 'b2') : page(undefined, 'b2', 'b3'),
    );
});

it('shows all loaded pages as one list without repeating an item', async () => {
  const second = deferred<Page<Bot>>();
  list
    .mockResolvedValueOnce(page('second', 'b1', 'b2'))
    .mockImplementationOnce(() => second.promise);
  const { result } = open(useList);
  expect(result.current.state).toBe('loading');
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', fresh: true, more: { loading: false } });
  let came: Promise<boolean> | undefined;
  act(() => void (came = result.current.more?.load()));
  await tick();
  expect(result.current).toMatchObject({ refreshing: false, fresh: true, more: { loading: true } });
  second.resolve({ items: [{ id: 'b2', name: 'newer' }, { id: 'b3' }] });
  await tick();
  await expect(came).resolves.toBe(true);
  expect(result.current).toMatchObject({
    state: 'ready',
    value: { items: [{ id: 'b1' }, { id: 'b2', name: 'newer' }, { id: 'b3' }] },
    fresh: true,
    more: undefined,
  });
  expect(cursors()).toEqual([undefined, 'second']);
});

it('keeps every page while it refreshes them all', async () => {
  const { result } = await openBothPages();
  const second = deferred<Page<Bot>>();
  list
    .mockResolvedValueOnce(page('moved', 'b0', 'b1'))
    .mockImplementationOnce(() => second.promise);
  act(() => void result.current.refresh());
  await tick();
  expect(ids(result.current)).toEqual(['b1', 'b2', 'b3']);
  expect(result.current).toMatchObject({ refreshing: true, fresh: false });
  second.resolve(page(undefined, 'b2', 'b3'));
  await tick();
  expect(ids(result.current)).toEqual(['b0', 'b1', 'b2', 'b3']);
  expect(result.current).toMatchObject({ refreshing: false, fresh: true });
  expect(cursors()).toEqual([undefined, 'second', undefined, 'moved']);
});

it('keeps every page when a refresh fails halfway', async () => {
  const { result } = await openBothPages();
  list.mockResolvedValueOnce(page('second', 'b0')).mockRejectedValueOnce(failure(503));
  let answered: Promise<boolean> | undefined;
  act(() => void (answered = result.current.refresh()));
  await tick();
  await expect(answered).resolves.toBe(false);
  expect(ids(result.current)).toEqual(['b1', 'b2', 'b3']);
  expect(result.current).toMatchObject({ fresh: false, problem: { error: { status: 503 } } });
});

it('gives up a page on its way when the list is refreshed', async () => {
  const { result } = open(useList);
  await tick();
  list.mockImplementationOnce(() => new Promise(() => undefined));
  let came: Promise<boolean> | undefined;
  act(() => void (came = result.current.more?.load()));
  await tick();
  act(() => void result.current.refresh());
  await tick();
  await expect(came).resolves.toBe(false);
  expect(list.mock.calls[1]?.[1].aborted).toBe(true);
  expect(cursors()).toEqual([undefined, 'second', undefined]);
  expect(result.current).toMatchObject({ fresh: true, more: { loading: false } });
});

it('tells a page that did not come from a list that could not be refreshed', async () => {
  const { result } = open(useList);
  await tick();
  list.mockRejectedValueOnce(failure(503));
  let came: Promise<boolean> | undefined;
  act(() => void (came = result.current.more?.load()));
  await tick();
  await expect(came).resolves.toBe(false);
  expect(ids(result.current)).toEqual(['b1', 'b2']);
  expect(result.current).toMatchObject({
    problem: undefined,
    more: { loading: false, problem: { error: { status: 503 }, retryAt: undefined } },
  });
  act(() => void result.current.more?.load());
  await tick();
  expect(ids(result.current)).toEqual(['b1', 'b2', 'b3']);
  expect(cursors()).toEqual([undefined, 'second', 'second']);
});

it('rejects a page that leads back to an earlier one', async () => {
  const { result } = open(useList);
  await tick();
  list.mockResolvedValueOnce(page('second', 'b9'));
  act(() => void result.current.more?.load());
  await tick();
  expect(ids(result.current)).toEqual(['b1', 'b2']);
  expect(result.current.more?.problem?.error.message).toContain('does not advance');
});

it.each([401, 403, 404])('withdraws every page when a further one answers %i', async (status) => {
  const { result } = open(useList);
  await tick();
  list.mockRejectedValueOnce(failure(status));
  act(() => void result.current.more?.load());
  await tick();
  expect(result.current).toMatchObject({ state: 'refused', status });
  expect(result.current.more).toBeUndefined();

  list.mockRejectedValueOnce(failure(503));
  act(() => void result.current.refresh());
  await tick();
  expect(result.current).toMatchObject({ state: 'refused', status });

  act(() => void result.current.refresh());
  await tick();
  expect(ids(result.current)).toEqual(['b1', 'b2']);
  expect(cursors()).toEqual([undefined, 'second', undefined, undefined]);
});

it('withdraws every page when a refresh is refused', async () => {
  const { result } = await openBothPages();
  list.mockRejectedValueOnce(failure(410));
  act(() => void result.current.refresh());
  await tick();
  expect(result.current).toMatchObject({ state: 'refused', status: 410 });
  expect(list).toHaveBeenCalledTimes(3);
});

it('keeps the list when only the cursor has expired', async () => {
  const { result } = open(useList);
  await tick();
  list.mockRejectedValueOnce(failure(410));
  act(() => void result.current.more?.load());
  await tick();
  expect(ids(result.current)).toEqual(['b1', 'b2']);
  expect(result.current.more?.problem?.error).toBeInstanceOf(PageExpired);
  expect(list).toHaveBeenCalledTimes(2);
});

it('takes a refused resource out of every page and keeps the age and failure of the list', async () => {
  const { result } = open(useListAndDetail);
  await tick();
  act(() => void result.current.list.more?.load());
  await tick();
  list.mockRejectedValueOnce(failure(503));
  act(() => void result.current.list.refresh());
  await tick();
  get.mockRejectedValueOnce(failure(403));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(ids(result.current.list)).toEqual(['b1', 'b3']);
  expect(result.current.list).toMatchObject({
    fresh: false,
    problem: { error: { status: 503 } },
  });
  expect(list).toHaveBeenCalledTimes(3);
});

it('does not let a page on its way bring a refused resource back', async () => {
  const { result } = open(useListAndDetail);
  await tick();
  const late = deferred<Page<Bot>>();
  list.mockImplementationOnce(() => late.promise);
  act(() => void result.current.list.more?.load());
  await tick();
  get.mockRejectedValueOnce(failure(404));
  act(() => void result.current.detail.refresh());
  await tick();
  late.resolve(page(undefined, 'b2', 'b3'));
  await tick();
  expect(ids(result.current.list)).toEqual(['b1', 'b3']);
  // The page was asked for before the refusal, so it does not contradict it.
  expect(get).toHaveBeenCalledTimes(2);
});

it('checks a refused resource again when a later page still names it', async () => {
  const { result } = open(useListAndDetail);
  await tick();
  get.mockRejectedValueOnce(failure(404));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(ids(result.current.list)).toEqual(['b1']);
  act(() => void result.current.list.more?.load());
  await tick();
  await tick();
  expect(get).toHaveBeenCalledTimes(3);
  expect(result.current.detail).toMatchObject({ state: 'ready', value: { id: 'b2' } });
  expect(ids(result.current.list)).toEqual(['b1', 'b2', 'b3']);
});

it('keeps what was loaded while the read is skipped', async () => {
  let input: string | typeof skip = skip;
  const { result, rerender } = open(() => useReadPages(bots, input));
  await tick();
  expect(result.current.state).toBe('skipped');
  await expect(result.current.refresh()).resolves.toBe(false);
  expect(list).not.toHaveBeenCalled();

  input = 'mine';
  rerender();
  await tick();
  act(() => void result.current.more?.load());
  await tick();
  input = skip;
  rerender();
  expect(result.current.state).toBe('skipped');
  expect(result.current.more).toBeUndefined();
  input = 'mine';
  rerender();
  expect(result.current).toMatchObject({
    state: 'ready',
    value: { items: [{ id: 'b1' }, { id: 'b2' }, { id: 'b3' }] },
  });
  await tick();
  expect(cursors()).toEqual([undefined, 'second']);

  input = 'other';
  rerender();
  expect(result.current.state).toBe('loading');
  await tick();
  expect(cursors()).toEqual([undefined, 'second', undefined]);
});

it('takes the age of the list from its first page', async () => {
  const { result } = open(useList);
  await tick();
  await tick(29_000);
  expect(result.current).toMatchObject({ fresh: true });
  act(() => void result.current.more?.load());
  await tick();
  expect(ids(result.current)).toEqual(['b1', 'b2', 'b3']);
  expect(result.current).toMatchObject({ fresh: true });
  await tick(1_000);
  expect(result.current).toMatchObject({ state: 'ready', fresh: false });
});

it('reads again only when asked to', async () => {
  const { result, unmount } = await openBothPages();
  await tick(600_000);
  act(() => focusManager.setFocused(false));
  await expect(result.current.refresh()).resolves.toBe(false);
  act(() => focusManager.setFocused(true));
  act(() => onlineManager.setOnline(false));
  act(() => onlineManager.setOnline(true));
  await tick();
  expect(list).toHaveBeenCalledTimes(2);

  unmount();
  await tick();
  const again = open(useList);
  expect(again.result.current.state).toBe('loading');
  await tick();
  expect(ids(again.result.current)).toEqual(['b1', 'b2']);
  expect(list).toHaveBeenCalledTimes(3);
});

it('waits as long as the server said, for the next page and for a refresh', async () => {
  const { result } = open(useList);
  await tick();
  const refusedAt = Date.now();
  list.mockRejectedValueOnce(failure(429, 20_000));
  act(() => void result.current.more?.load());
  await tick();
  expect(result.current.more?.problem?.retryAt).toBeGreaterThanOrEqual(refusedAt + 20_000);
  act(() => void result.current.refresh());
  await tick(19_000);
  expect(list).toHaveBeenCalledTimes(2);
  await tick(10_000);
  expect(cursors()).toEqual([undefined, 'second', undefined]);
  expect(result.current).toMatchObject({ fresh: true });
});

it('never shows one account the pages of another', async () => {
  const { result, rerender } = await openBothPages();
  const late = deferred<Page<Bot>>();
  list.mockImplementationOnce(() => late.promise).mockResolvedValue(page(undefined, 'other'));
  act(() => void result.current.refresh());
  await tick();
  const switched = switchAccount(rerender);
  expect(result.current.state).toBe('loading');
  expect(result.current.more).toBeUndefined();
  late.resolve(page(undefined, 'late'));
  await switched;
  expect(list.mock.calls[2]?.[1].aborted).toBe(true);
  expect(ids(result.current)).toEqual(['other']);
});

it('hides the pages while the sign-in is being checked, then reads all of them again', async () => {
  const { result, rerender } = await openBothPages();
  act(() => app.session.abort());
  app.verified = false;
  rerender();
  expect(result.current.state).toBe('loading');
  expect(result.current.more).toBeUndefined();
  await expect(result.current.refresh()).resolves.toBe(false);
  await tick(60_000);
  expect(list).toHaveBeenCalledTimes(2);

  Object.assign(app, { session: new AbortController(), verified: true });
  rerender();
  await tick();
  expect(cursors()).toEqual([undefined, 'second', undefined, 'second']);
  expect(ids(result.current)).toEqual(['b1', 'b2', 'b3']);
});

// Compiled with the rest of the sources, never run.
export function useTypeContract() {
  const reading = useReadPages(bots, 'mine');
  // @ts-expect-error a value exists only in the ready state
  void reading.value;
  if (reading.state === 'ready') reading.value.items satisfies readonly Bot[];
  // @ts-expect-error the spec decides the input type
  useReadPages(bots, 1);
  definePages({
    name: 'test.wrong',
    freshFor: 0,
    read: (_client, _input: null, cursor, signal) => list(cursor, signal),
    // @ts-expect-error the page decides the item type
    id: ({ missing }) => missing,
  });
}
