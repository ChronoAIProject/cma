import { QueryClient, QueryClientProvider, useSuspenseQuery } from '@tanstack/react-query';
import type { ReactNode } from 'react';

export function createFixtureQueryClient() {
  return new QueryClient();
}

export function createSuspenseQueryFixture<Value>(key: string, read: () => Promise<Value>) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return {
    Provider: ({ children }: { readonly children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
    useValue: () => useSuspenseQuery({ queryKey: [key], queryFn: read }).data,
    dispose: () => client.clear(),
  };
}
