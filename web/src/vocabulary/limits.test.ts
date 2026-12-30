import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { isModelBudgetRefusal, limitMessage, recheckSentence, retrySentence } from './limits';

afterEach(() => vi.useRealTimers());

it('uses the supplied retry deadline for a request throttle, not for a full allowance', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-12-01T12:00:00Z'));
  expect(limitMessage(new ApiError(429, 'detail', 'rate_limited', undefined, 47_000))).toMatch(
    /Too many requests.*12:00:47.*UTC/,
  );
  expect(limitMessage(new ApiError(429, 'detail', 'sandbox_limit_reached'))).toMatch(
    /Sandbox allowance is full/,
  );
  expect(limitMessage(new ApiError(429, 'detail', 'unknown'))).toBeUndefined();
  expect(limitMessage(new ApiError(503, 'detail', 'sandbox_capacity_unavailable'))).toMatch(
    /Sandbox capacity is temporarily full/,
  );
  const working = new ApiError(503, 'detail', 'session_capacity_unavailable', undefined, 60_000);
  expect(limitMessage(working)).toMatch(
    /^Too many Agents are working at the same time\. Try again after .*12:01:00.*UTC\.$/,
  );
  expect(limitMessage(new ApiError(503, 'detail', 'admission_paused'))).toBe(
    'CMA has paused new work. Work that is already running continues. Wait a moment, then try again.',
  );
});

it('names the same time for another attempt and for another look', () => {
  const time = Date.parse('2026-12-01T12:00:47Z');
  expect(retrySentence(time)).toMatch(/^Try again after .*12:00:47.*UTC\.$/);
  expect(recheckSentence(time)).toBe(retrySentence(time).replace('Try', 'Check'));
});

it('extracts the server reset from daily quota guidance and keeps billing separate', () => {
  const budget = new ApiError(
    402,
    'The daily window resets at 2026-12-03T14:30:00Z. Untrusted trailing detail.',
    'owner_budget_exhausted',
  );
  const message = limitMessage(budget);
  const resetDate = new Intl.DateTimeFormat(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  }).format(new Date('2026-12-03T14:30:00Z'));
  expect(message).toContain(resetDate);
  expect(message).toMatch(/daily model budget.*14:30:00.*UTC/);
  expect(message).not.toContain('Untrusted trailing detail');
  expect(isModelBudgetRefusal(budget)).toBe(true);
  const credits = new ApiError(
    402,
    'The daily window resets at 2026-12-03T14:30:00Z.',
    'insufficient_credits',
  );
  expect(limitMessage(credits)).toMatch(/insufficient credits.*Sandbox owner/);
  expect(limitMessage(credits)).not.toMatch(/resets|UTC/);
  expect(isModelBudgetRefusal(credits)).toBe(false);
});

it('omits invalid reset dates and rejects contradictory status and code', () => {
  expect(
    limitMessage(
      new ApiError(
        402,
        'The daily window resets at 2026-02-30T00:00:00Z.',
        'owner_budget_exhausted',
      ),
    ),
  ).toMatch(/after the daily budget resets/);
  expect(limitMessage(new ApiError(429, 'detail', 'owner_budget_exhausted'))).toBeUndefined();
});
