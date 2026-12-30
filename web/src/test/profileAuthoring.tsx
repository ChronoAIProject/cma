import { createClient } from '@cma/client';
import { render } from '@testing-library/react';
import { vi } from 'vitest';
import { App } from '../App';
import { CmaClientProvider } from '../api/context';
import { createProfileViewsClient } from '../api/profiles';
import { createRestWebClient } from '../api/rest';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';

export function profileAuthoringTransport() {
  const requests: { readonly url: URL; readonly method: string }[] = [];
  const fetch = vi.fn<typeof globalThis.fetch>(async (input, init) => {
    const url = new URL(String(input), 'https://cma.example.test');
    const method = init?.method ?? 'GET';
    requests.push({ url, method });
    if (url.pathname === '/api/v1/sandboxes' || url.pathname === '/api/v1/organizations')
      return Response.json({ items: [] });
    throw new Error(`Unexpected legacy route request ${method} ${url.pathname}`);
  });
  return {
    requests,
    writes: () => requests.filter(({ method }) => method !== 'GET'),
    render: (owner = 'research-owner', path = '/profiles') => {
      window.history.replaceState({}, '', path);
      const sdk = createClient({ fetch, credential: () => owner });
      const auth = {
        current: async () => ({
          status: 'authenticated' as const,
          user: {
            id: owner,
            handle: owner,
            visitor: false,
            capabilities: ['manage_own_profiles' as const],
          },
        }),
        signIn: async () => {},
        signOut: async () => {},
      };
      return render(
        <AuthContextProvider tabCleanup={tabCleanup} provider={auth}>
          <CmaClientProvider
            client={createRestWebClient(sdk)}
            profiles={createProfileViewsClient(sdk)}
          >
            <App />
          </CmaClientProvider>
        </AuthContextProvider>,
      );
    },
  };
}
