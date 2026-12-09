import { ApiError, TransportError } from '@cma/client';
import { QueryClient } from '@tanstack/react-query';
import { readRetryDelay } from '../agent/transport/readRetry';

export function createQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        retry: (failures, error) =>
          failures < 3 &&
          (error instanceof TransportError || (error instanceof ApiError && error.isRetryable)),
        retryDelay: (attempt, error) => readRetryDelay(error, attempt + 1),
        refetchOnWindowFocus: true,
        refetchIntervalInBackground: false,
      },
    },
  });
}
