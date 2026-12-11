import { expect, it, vi, afterEach } from 'vitest';
import { readInterval, readStaleTime } from './readPolicy';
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
