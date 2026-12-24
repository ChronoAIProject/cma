import { ApiError, retryDelay, TransportError } from '@cma/client';
import { QueryClient } from '@tanstack/react-query';

export function createQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        retry: (failures, error) =>
          failures < 3 &&
          (error instanceof TransportError || (error instanceof ApiError && error.isRetryable)),
        retryDelay: (attempt, error) => retryDelay(error, attempt + 1, 'read'),
        refetchOnWindowFocus: true,
        refetchIntervalInBackground: false,
      },
    },
  });
}
