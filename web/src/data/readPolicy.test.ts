import { expect, it, vi, afterEach } from 'vitest';
import { hierarchyFailureDelay, readInterval, readStaleTime } from './readPolicy';
afterEach(() => vi.useRealTimers());
it('backs off unchanged active work and retains the four healthy-idle cadences', () => {
  const active = { resourceClass: 'operation', activity: 'pending' } as const;
  expect([0, 1, 2, 3].map((unchanged) => readInterval(active, undefined, unchanged))).toEqual([
    2000, 5000, 15000, 15000,
  ]);
  expect(readInterval({ resourceClass: 'authority', activity: 'idle' }, undefined, 0)).toBe(30000);
  expect(readInterval({ resourceClass: 'lifecycle', activity: 'idle' }, undefined, 0)).toBe(60000);
  expect(readInterval({ resourceClass: 'accessRequests', activity: 'idle' }, undefined, 0)).toBe(
    60000,
  );
  for (const resourceClass of [
    'conversation',
    'membership',
    'hierarchy',
    'detail',
    'facts',
    'usage',
    'report',
    'document',
    'browser',
  ] as const)
    expect(readInterval({ resourceClass, activity: 'idle' }, undefined, 0)).toBe(false);
  expect(readStaleTime('detail')).toBe(120000);
});
it('applies earlier proof boundaries and server retry floors', () => {
  vi.useFakeTimers();
  vi.setSystemTime(1000);
  const policy = { resourceClass: 'authority', activity: 'idle' } as const;
  expect(
    readInterval(
      policy,
      {
        kind: 'ready',
        result: { value: true, validUntil: 4000, refreshAt: 2000 },
        refreshing: false,
      },
      0,
    ),
  ).toBe(1000);
  expect(
    readInterval(policy, { kind: 'error', httpStatus: 429, transient: true, retryAt: 42000 }, 0),
  ).toBe(41000);
  for (const httpStatus of [401, 403, 404])
    expect(readInterval(policy, { kind: 'error', httpStatus, transient: false }, 0)).toBe(false);
});

it.each([
  [{ transient: true }, 30_000],
  [{ transient: true, httpStatus: 429, retryAt: 11_000 }, 30_000],
  [{ transient: true, httpStatus: 503, retryAt: 91_000 }, 90_000],
  [{ transient: true, retryAt: 500 }, 30_000],
  [{ transient: true, httpStatus: 401, retryAt: 91_000 }, false],
  [{ transient: true, httpStatus: 403, retryAt: 91_000 }, false],
  [{ transient: true, httpStatus: 404, retryAt: 91_000 }, false],
  [{ httpStatus: 410, retryAt: 91_000 }, false],
  [{ transient: false, httpStatus: 408, retryAt: 91_000 }, false],
  [{}, false],
] as const)('bounds hierarchy recovery for %j', (failure, delay) => {
  vi.useFakeTimers();
  const now = 1000;
  vi.setSystemTime(now);
  expect(hierarchyFailureDelay(failure, now)).toBe(delay);
  expect(
    readInterval(
      { resourceClass: 'hierarchy', activity: 'idle' },
      { kind: 'error', transient: false, ...failure },
      0,
    ),
  ).toBe(delay);
});
