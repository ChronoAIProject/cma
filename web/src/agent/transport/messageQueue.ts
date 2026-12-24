import type { Queue } from '../live/connection';
import type { AgentV2Session } from './client';

/** Checks the account before each request, and once more before an answer is given away. */
export const messageQueue = (session: AgentV2Session): Queue => ({
  async list(signal, leaves) {
    await session.authorizeBackground(signal);
    leaves?.();
    const { data } = await session.responses.listQueuedInputs(session.journal.agentId, { signal });
    await session.authorizeBackground(signal);
    return data.map(({ response, command_revision: revision, text, editable }) => {
      const { command_id: commandId, response_id: responseId } = response.receipt;
      if (responseId === null) throw new Error('A waiting message does not name its response.');
      return { commandId, responseId, revision, text, locked: editable ? undefined : true };
    });
  },
  async reviews(signal, leaves) {
    const commandIds: string[] = [];
    let after: string | undefined;
    do {
      await session.authorizeBackground(signal);
      if (after === undefined) leaves?.();
      const { agentId } = session.journal;
      const page = await session.responses.listCommandReviews(agentId, { after, signal });
      // An older server does not have this route.
      if (page === null) break;
      commandIds.push(...page.data.map((row) => row.command_id));
      after = page.next_after ?? undefined;
    } while (after !== undefined);
    await session.authorizeBackground(signal);
    return commandIds;
  },
});
