import { ProtocolError, type Cma, type MessageFeedback } from '@cma/client';
import type { CmaWebClient } from '../client';

export function messageFeedbackClient(
  agents: Cma['agents'],
): Pick<
  CmaWebClient,
  'readMessageFeedback' | 'setMessageFeedback' | 'readFeedbackDetails' | 'setFeedbackReasons'
> {
  return {
    readFeedbackDetails: (agent, message, options) =>
      agents.feedbackDetails(agent, message, options),
    setFeedbackReasons: (agent, message, body, options) =>
      agents.setFeedbackReasons(agent, message, body, options),
    setMessageFeedback: (agent, message, vote, options) =>
      agents.setMessageFeedback(agent, message, vote, options),
    readMessageFeedback: async (agent, options) => {
      const result: MessageFeedback[] = [];
      const seen = new Set<string>();
      let after: number | undefined;
      do {
        const page = await agents.messageFeedback(agent, { ...options, limit: 200, after });
        for (const item of page.items) {
          if (seen.has(item.message_id))
            throw new ProtocolError('Agent Manager returned duplicate message feedback.');
          seen.add(item.message_id);
          result.push(item);
        }
        after = page.next ?? undefined;
      } while (after !== undefined);
      return result;
    },
  };
}
