import { act } from '@testing-library/react';
import { expect, it } from 'vitest';
import { unavailableClient } from '../../api/client';
import { deferred } from '../testing/deferred.test-support';
import {
  all,
  app,
  busy,
  detail,
  failure,
  get,
  idle,
  list,
  open,
  owner,
  ownerOf,
  setUpReads,
  tick,
  type Bot,
} from './read.test-support';
import { useOutcomes } from './useOutcomes';
import { useRead } from './useRead';
import { useReadCache } from './useReadCache';

const usePage = () => ({
  detail: useRead(detail, 'b1'),
  owner: useRead(ownerOf, 'b1'),
  list: useRead(all, 1),
  reads: useReadCache(),
});

setUpReads();

it('shows a command result at once and discards answers from before it', async () => {
  const { result } = open(usePage);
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

it('reaches the page although the sign-in was checked again in the meantime', async () => {
  const session = new AbortController();
  app.session = session.signal;
  const { result, rerender } = open(usePage);
  await tick();
  const { accept, refresh } = result.current.reads; // As a click handler holds them.
  act(() => session.abort());
  app.verified = false;
  rerender();
  await tick();
  Object.assign(app, { session: undefined, verified: true });
  rerender();
  await tick(); // This answer comes from before the command has finished.
  expect(result.current.detail).toMatchObject({ value: idle, fresh: true });

  get.mockResolvedValue(busy);
  list.mockResolvedValue(['b1', 'b2', 'b3']);
  act(() => {
    accept(detail, 'b1', busy);
    refresh(all);
  });
  await tick();
  expect(result.current).toMatchObject({
    detail: { value: busy, fresh: true },
    list: { value: ['b1', 'b2', 'b3'], fresh: true },
  });
});

it('keeps a command result that arrives while the sign-in is being checked', async () => {
  const session = new AbortController();
  app.session = session.signal;
  const { result, rerender } = open(usePage);
  await tick();
  act(() => session.abort());
  app.verified = false;
  rerender();
  act(() => result.current.reads.accept(detail, 'b1', busy));
  await tick();
  expect(result.current.detail.state).toBe('loading');
  expect(get).toHaveBeenCalledOnce();
  get.mockImplementation(() => new Promise(() => undefined));
  Object.assign(app, { session: undefined, verified: true });
  rerender();
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'ready', value: busy, fresh: false });
});

it('reaches the page although the API client was replaced in the meantime', async () => {
  const { result, rerender } = open(usePage);
  await tick();
  const { accept } = result.current.reads;
  app.client = { ...unavailableClient };
  rerender();
  await tick();
  get.mockImplementation(() => new Promise(() => undefined));
  act(() => accept(detail, 'b1', busy));
  await tick();
  expect(result.current.detail).toMatchObject({ value: busy, fresh: false });
});

it('never gives the result of one account to the next one', async () => {
  const { result, rerender } = open(usePage);
  await tick();
  const { accept } = result.current.reads;
  const secret = { id: 'secret', busy: true };
  app.epoch = 1;
  rerender();
  act(() => accept(detail, 'b1', secret));
  await tick();
  await tick();
  act(() => accept(detail, 'b1', secret));
  await tick();
  expect(result.current.detail).toMatchObject({ value: idle });
  expect(JSON.stringify(app.cache.getQueriesData({}))).not.toContain('secret');
});

it('does not start a read that no page has opened', async () => {
  const { result } = open(useReadCache);
  act(() => {
    result.current.accept(detail, 'b1', busy);
    result.current.refresh(detail);
  });
  await tick();
  expect(get).not.toHaveBeenCalled();
  expect(app.cache.getQueryCache().getAll()).toHaveLength(0);
});

it('does not report success for a refresh that another update has cancelled', async () => {
  const { result } = open(usePage);
  await tick();
  get.mockImplementation(() => new Promise(() => undefined));
  let answered: boolean | undefined;
  act(() => void result.current.detail.refresh().then((value) => (answered = value)));
  await tick();
  get.mockRejectedValue(failure(503));
  act(() => result.current.reads.accept(detail, 'b1', busy));
  await tick(20_000);
  expect(answered).toBe(false);
});

it('tells a part of the app that asks for nothing what the reads of others brought', async () => {
  const seen: unknown[] = [];
  const watcher = open(() =>
    useOutcomes(detail, (resource) => {
      const begun = get.mock.calls.length;
      return (outcome) => seen.push({ resource, begun, ...outcome });
    }),
  );
  const { result } = open(usePage);
  await tick();
  const resource = { bot: 'b1' };
  expect(seen).toEqual([{ resource, begun: 0, value: idle }]);
  get.mockRejectedValue(failure(404));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(seen).toHaveLength(2);
  expect(seen[1]).toMatchObject({ resource, begun: 1, error: { status: 404 } });

  // What a command shows is no outcome, but the read that follows it is.
  get.mockImplementation(() => new Promise(() => undefined));
  act(() => result.current.reads.accept(detail, 'b1', busy));
  await tick();
  expect(seen).toHaveLength(2);
  get.mockResolvedValue(busy);
  act(() => result.current.reads.refresh(detail));
  await tick();
  expect(seen).toHaveLength(3);
  expect(seen[2]).toMatchObject({ value: busy });

  watcher.unmount();
  act(() => result.current.reads.refresh(detail));
  await tick();
  expect(seen).toHaveLength(3);
});

it('follows reads that start together with the part of the app that watches them', async () => {
  const seen: unknown[] = [];
  open(() => {
    useOutcomes(detail, () => (outcome) => seen.push(outcome));
    return useRead(detail, 'b1');
  });
  await tick();
  expect(seen).toEqual([{ value: idle }]);
});
