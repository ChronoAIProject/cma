import { createClient } from '@cma/client';
import { tabStorage } from '../state/persisted';
import { createAgentTransport } from './transport/client';

/**
 * What a client needs for a tab that has chosen the older protocol, with `alice` signed in. A
 * message goes out through the `runAgent` of the client. The server remembers none of them.
 */
export function olderProtocol() {
  const sdk = createClient({
    fetch: async (url) =>
      String(url).endsWith('/agui/run/receipt')
        ? new Response('null', { headers: { 'content-type': 'application/json' } })
        : new Response(null, { status: 404 }),
  });
  return {
    agentTransport: createAgentTransport(sdk, {
      storage: tabStorage(),
      currentUser: async () => 'alice',
    }),
  };
}
