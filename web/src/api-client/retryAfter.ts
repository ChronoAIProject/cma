import { validRetryDelay } from './retry.js';

export function retryAfterMilliseconds(response: Response): number | undefined {
  const value = response.headers.get('retry-after')?.trim();
  if (value === undefined || value === '') return undefined;
  return validRetryDelay(
    /^[0-9]+$/.test(value) ? Number(value) * 1000 : Math.ceil(Date.parse(value) - Date.now()),
  );
}
