import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import {
  AgentMessages,
  conversationFromTranscript,
  IdentityChangedError,
  InputStore,
  isIdentityChanged,
  messageServer,
  savedMessages,
  type InputServer,
  type MessageServers,
} from '../agent';
import { currentSignIn } from '../state/signIn';
import { tabStorage } from '../state/persisted';
import type { ResourceViewsClient } from './client';

export interface SharedAgentPage {
  readonly web: CmaWebClient;
  readonly client: ResourceViewsClient;
  readonly agentId: string;
  readonly viewerId?: string;
  /** Fails if this person may not write to the Agent now. */
  readonly requireAccess: () => Promise<void>;
  /** An answer that can mean that the access has changed. */
  readonly onAccessDoubt: () => void;
  readonly restore: (text: string) => boolean;
}

/**
 * The older route keeps a key for 24 hours, also after a new sign-in. The hour less is for slow
 * requests. On the newer one a key belongs to the sign-in.
 */
const OLDER_ROUTE_KEEPS_KEY_MS = 23 * 60 * 60 * 1000;

/**
 * The messages that this tab sent to an Agent somebody shared with this person. The tab keeps the
 * protocol that it once chose for an Agent, as on the owner's page.
 */
export async function openSharedAgentMessages(page: SharedAgentPage, signal: AbortSignal) {
  const { web, client, agentId, viewerId } = page;
  const transport = web.agentTransport;
  if (!transport) throw new Error('This client cannot send messages.');
  const newer = await transport.open(agentId, { signal });
  const session = newer ?? transport.legacySession(agentId, viewerId);
  signal.throwIfAborted();
  if (!session || session.owner !== viewerId) throw new IdentityChangedError();

  const requireIdentity = transport.identityFence();
  const { record } = session.journal;
  const place = { storage: tabStorage(), user: session.owner, agent: agentId, ...record };
  const records = savedMessages(place, requireIdentity);
  const store = new InputStore(records, currentSignIn, page.restore);
  const requests: Pick<InputServer, 'find' | 'submit' | 'keepsKeyMs'> = newer
    ? messageServer(newer.responses, agentId, () => session.authorizeInput())
    : {
        // This route finds nothing by its key and names no command. It goes with the older protocol.
        keepsKeyMs: OLDER_ROUTE_KEEPS_KEY_MS,
        submit: async ({ id, text }) => {
          await client.agents.input(agentId, { text }, { idempotencyKey: id });
          return undefined;
        },
      };
  const servers = (watched: Watch): MessageServers => ({
    input: {
      ...requests,
      submit: (message, rekeyed) => watched(() => requests.submit(message, rekeyed)),
      requireAccess: () => watched(page.requireAccess),
      check: () => watched(() => session.authorizeInput()),
    },
    questions: newer && {
      check: () => watched(() => session.authorize()),
      status: (command) => watched(() => newer.responses.readCommand(command, { timeoutMs: 5000 })),
      readable: async () => {
        await web.readAgentTranscript(agentId);
        return true;
      },
    },
  });
  return new AgentMessages(
    store,
    servers(watch(page, [401, 403, 404, 409, 503])),
    servers(watch(page, [])),
    async () => conversationFromTranscript(await web.readAgentTranscript(agentId)),
  );
}

type Watch = <T>(request: () => Promise<T>) => Promise<T>;

/**
 * Another account always ends what the page shows. The other answers only let the page check the
 * access again. That can take the page away, with the text in its box, so it needs a press.
 */
function watch({ onAccessDoubt }: SharedAgentPage, doubts: readonly number[]): Watch {
  return async (request) => {
    try {
      return await request();
    } catch (error) {
      if (isIdentityChanged(error) || (error instanceof ApiError && doubts.includes(error.status)))
        onAccessDoubt();
      throw error;
    }
  };
}
