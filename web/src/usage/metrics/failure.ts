import { ApiError } from '@cma/client';
import { UsageBackoff } from './request';
import { UsageObservationLimit } from '../../data/retry';

export interface MetricsFailure {
  readonly title: string;
  readonly message: string;
  readonly retryAt?: number;
  readonly denied: boolean;
  readonly expired: boolean;
  readonly signInRequired?: boolean;
}

export function invalidatesUsageReport(failure?: MetricsFailure): boolean {
  return Boolean(failure?.denied || failure?.expired || failure?.signInRequired);
}

export function metricsFailure(error: unknown): MetricsFailure {
  const base = { denied: false, expired: false };
  if (error instanceof UsageObservationLimit)
    return {
      ...base,
      title: 'This report is taking longer than expected',
      message:
        'Automatic checks have paused after two minutes. Check again, or choose a shorter range. Your selection is preserved.',
    };
  if (error instanceof UsageBackoff)
    return {
      ...base,
      title: 'Usage reporting is busy',
      message: 'Wait before retrying. Your selection is preserved.',
      retryAt: error.retryAt,
    };
  if (error instanceof ApiError) {
    if (error.isUnauthenticated)
      return {
        ...base,
        signInRequired: true,
        title: 'Your sign-in has expired',
        message: 'Sign in again to view usage.',
      };
    if (error.status === 403 || error.status === 404)
      return {
        ...base,
        denied: true,
        title: 'Usage access unavailable',
        message:
          'Your current account cannot read this usage selection. Check your access or choose another selection.',
      };
    if (error.status === 410)
      return {
        ...base,
        expired: true,
        title: 'Usage report failed or expired',
        message: 'Refresh to create a new report. Your selection is preserved.',
      };
    if (error.status === 429)
      return {
        ...base,
        title: 'Usage reporting is busy',
        message: 'Wait before retrying. Your selection is preserved.',
        retryAt: Date.now() + Math.max(1000, error.retryAfterMs ?? 60000),
      };
    if (error.status === 503)
      return {
        ...base,
        retryAt: error.retryAfterMs === undefined ? undefined : Date.now() + error.retryAfterMs,
        title: 'Usage reporting is unavailable',
        message: 'Usage could not be loaded. Try again later; unavailable data is not zero usage.',
      };
  }
  return { ...base, title: 'Could not load usage', message: 'Retry to load this selection.' };
}
