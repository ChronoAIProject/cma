import type { AnswerContext } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import type { ApprovalDecision } from './controllerTypes';

export function legacyAgentInput(
  agentId: string,
  runId: string,
  input: string | { readonly id: string; readonly decision: ApprovalDecision },
  answerContext: AnswerContext | undefined,
): Parameters<CmaWebClient['runAgent']>[0] {
  return {
    threadId: agentId,
    runId,
    ...(answerContext ? { forwardedProps: { answerContext } } : {}),
    ...(typeof input === 'string'
      ? { messages: [{ role: 'user' as const, content: input }] }
      : {
          resume: [
            {
              interruptId: input.id,
              status: 'resolved' as const,
              payload: { decision: input.decision },
            },
          ],
        }),
  };
}
