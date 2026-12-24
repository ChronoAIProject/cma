import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../../data/testing/deferred.test-support';
import { DueRead } from './dueRead';

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms);

function permitted(read: (signal: AbortSignal) => Promise<number | undefined>) {
  const run = vi.fn(read);
  const due = new DueRead(run);
  due.permit(true);
  return { run, due };
}

it('runs when it is asked for, and again after the time that the read gives', async () => {
  const { run, due } = permitted(async () => 1000);
  await wait(5000);
  expect(run).not.toHaveBeenCalled();
  due.request();
  expect(run).toHaveBeenCalledOnce();
  await wait(999);
  expect(run).toHaveBeenCalledOnce();
  await wait(1);
  expect(run).toHaveBeenCalledTimes(2);
  due.permit(false);
});

it('never runs twice at once, and once more if it was asked for meanwhile', async () => {
  const first = deferred<undefined>();
  const { run, due } = permitted(() => first.promise);
  due.request();
  due.request();
  due.request();
  expect(run).toHaveBeenCalledOnce();
  first.resolve(undefined);
  await wait(0);
  expect(run).toHaveBeenCalledTimes(2);
  await wait(60_000);
  expect(run).toHaveBeenCalledTimes(2);
});

it('serves nobody before the time that the server named', async () => {
  const { run, due } = permitted(async () => undefined);
  due.holdUntil(Date.now() + 20_000);
  due.request();
  await wait(10_000);
  due.request();
  await wait(9999);
  expect(run).not.toHaveBeenCalled();
  await wait(1);
  expect(run).toHaveBeenCalledOnce();
});

it('keeps to the latest of several times', async () => {
  const { run, due } = permitted(async () => undefined);
  due.holdUntil(Date.now() + 20_000);
  due.holdUntil(Date.now() + 5000);
  due.request();
  await wait(19_999);
  expect(run).not.toHaveBeenCalled();
  await wait(1);
  expect(run).toHaveBeenCalledOnce();
});

it('lets a waiting time go on while it may not run', async () => {
  const { run, due } = permitted(async () => 5000);
  due.request();
  await wait(1000);
  due.permit(false);
  await wait(1000);
  due.permit(true);
  await wait(2999);
  expect(run).toHaveBeenCalledOnce();
  await wait(1);
  expect(run).toHaveBeenCalledTimes(2);
  due.permit(false);
  await wait(60_000);
  expect(run).toHaveBeenCalledTimes(2);
  due.permit(true);
  expect(run).toHaveBeenCalledTimes(3);
  due.permit(false);
});

it('cuts a read off without its permission and owes it from then on', async () => {
  const signals: AbortSignal[] = [];
  const answers = [deferred<number | undefined>(), deferred<number | undefined>()];
  const { run, due } = permitted((signal) => {
    signals.push(signal);
    return answers[signals.length - 1]!.promise;
  });
  due.request();
  due.permit(false);
  expect(signals[0]!.aborted).toBe(true);
  expect(due.owed).toBe(true);
  // The late answer of the old run decides nothing.
  answers[0]!.resolve(1000);
  await wait(5000);
  expect(run).toHaveBeenCalledOnce();
  due.permit(true);
  expect(run).toHaveBeenCalledTimes(2);
  answers[1]!.resolve(undefined);
  await wait(5000);
  expect(run).toHaveBeenCalledTimes(2);
  expect(due.owed).toBe(false);
});

it('forgets what was due', async () => {
  const { run, due } = permitted(async () => 1000);
  due.request(Date.now() + 1000);
  due.clear();
  await wait(5000);
  expect(run).not.toHaveBeenCalled();
});

it('waits longer than the longest timer of a browser', async () => {
  const { run, due } = permitted(async () => undefined);
  const month = 31 * 24 * 3600 * 1000;
  due.request(Date.now() + month);
  await wait(month - 1);
  expect(run).not.toHaveBeenCalled();
  await wait(1);
  expect(run).toHaveBeenCalledOnce();
});

it('cancels the requests that a finished read has left behind', async () => {
  let signal: AbortSignal | undefined;
  const { due } = permitted(async (current) => void (signal = current));
  due.request();
  expect(signal!.aborted).toBe(false);
  await wait(0);
  expect(signal!.aborted).toBe(true);
});
