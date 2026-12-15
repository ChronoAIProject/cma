import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { createSettingsRead } from './settingsRead';

afterEach(() => vi.restoreAllMocks());

it('leaves a healthy sample eligible for foreground refresh and coalesces early hints', async () => {
  const clock = vi.spyOn(Date, 'now').mockReturnValue(100);
  const plan = createSettingsRead<string>();
  const load = vi.fn().mockResolvedValueOnce('first').mockResolvedValueOnce('fresh');
  const read = () => plan.read(new AbortController().signal, load, () => false, 0);
  expect(await read()).toEqual({ value: { kind: 'snapshot', view: 'first' } });
  clock.mockReturnValue(200);
  expect((await read()).recovery).toMatchObject({ nextAt: 1100 });
  clock.mockReturnValue(1099);
  expect((await read()).recovery).toMatchObject({ nextAt: 1100 });
  expect(load).toHaveBeenCalledOnce();
  clock.mockReturnValue(1100);
  expect(await read()).toEqual({ value: { kind: 'snapshot', view: 'fresh' } });
  expect(load).toHaveBeenCalledTimes(2);
});

it('keeps the refusal across automatic reads and an explicit 503 with a longer floor', async () => {
  const clock = vi.spyOn(Date, 'now').mockReturnValue(100);
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const plan = createSettingsRead<string>();
  const load = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(403, 'Denied'))
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable', undefined, undefined, 90_000))
    .mockResolvedValueOnce('allowed');
  const read = () => plan.read(new AbortController().signal, load, () => false, 0);
  expect((await read()).value).toMatchObject({ failure: { kind: 'denied' } });
  await read();
  expect(load).toHaveBeenCalledOnce();
  plan.requestRetry();
  expect((await read()).value).toMatchObject({ failure: { kind: 'denied' }, retryAt: 90_100 });
  clock.mockReturnValue(90_099);
  plan.requestRetry();
  expect((await read()).recovery).toMatchObject({ nextAt: 90_100 });
  expect(load).toHaveBeenCalledTimes(2);
  clock.mockReturnValue(90_100);
  expect((await read()).value).toEqual({ kind: 'snapshot', view: 'allowed' });
  expect(load).toHaveBeenCalledTimes(3);
});
