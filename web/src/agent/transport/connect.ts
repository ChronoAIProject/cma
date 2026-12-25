import type { CmaWebClient } from '../../api/client';
import type { ReadRuntime } from '../../data/readRuntime';
import type { CheckedAccount, Connected, Place } from '../live/connection';
import { aguiConnection } from './aguiConnection';
import type { AgentV2Session } from './client';
import { aguiMessages, responsesMessages } from './messageRequests';
import { takeOpeningReads } from './openingReads';
import { responsesConnection } from './responsesConnection';

/** Once per open conversation. The tab keeps the protocol that it has chosen for an Agent. */
export async function connect(
  client: CmaWebClient,
  runtime: ReadRuntime,
  agentId: string,
  signal: AbortSignal,
  { user, place }: { readonly user?: string; readonly place?: Place } = {},
): Promise<Connected> {
  // Taken before anything is awaited, because the link that prepared them soon lets them go.
  const opening = takeOpeningReads(client, agentId, signal, place && { agentId, ...place });
  const transport = client.agentTransport;
  try {
    const session = await transport?.openForLoad(agentId, { signal, owner: user });
    if (session)
      return {
        connection: responsesConnection(client, runtime, session, opening),
        account: checkedAccount(client, session, () => responsesMessages(session)),
      };
  } catch (error) {
    opening?.dispose();
    throw error;
  }
  // The older protocol reads everything itself.
  opening?.dispose();
  const older = transport?.legacySession(agentId, user);
  // The account was checked just now, so the first load does not ask again.
  older?.retainEntryHandoff();
  return {
    connection: aguiConnection(client, agentId, older),
    account:
      older &&
      checkedAccount(client, older, (conversation) => aguiMessages(client, older, conversation)),
  };
}

function checkedAccount(
  client: CmaWebClient,
  session: AgentV2Session,
  messages: CheckedAccount['messages'],
): CheckedAccount {
  return {
    user: session.owner,
    check: (signal) => session.authorizeInput(signal),
    requireCurrent: client.agentTransport!.identityFence(),
    record: session.journal.record,
    messages,
  };
}
