import { ApiError, TransportError } from '@cma/client';
import { expect, it } from 'vitest';
import { invalidatesUsageReport, metricsFailure } from './failure';

it('classifies authentication expiry separately from a refused selection', () => {
  const failure = metricsFailure(new ApiError(401, 'Authentication required', 'not_authenticated'));
  expect(failure.signInRequired).toBe(true);
  expect(failure.denied).toBe(false);
  expect(invalidatesUsageReport(failure)).toBe(true);
});

it.each([403, 404])('keeps the selection-access message on HTTP %s', (status) => {
  const failure = metricsFailure(new ApiError(status, 'Access refused'));
  expect(failure.title).toBe('Usage access unavailable');
  expect(failure.signInRequired).toBeUndefined();
  expect(invalidatesUsageReport(failure)).toBe(true);
});

it('offers ordinary retry for transport failure', () => {
  const failure = metricsFailure(new TransportError('Connection interrupted'));
  expect(failure.title).toBe('Could not load usage');
  expect(failure.signInRequired).toBeUndefined();
  expect(invalidatesUsageReport(failure)).toBe(false);
});
