import {
  accessRequests,
  type AgentAccessRequest,
  type GithubConnectionApproval,
} from '../../agent/accessRequests';
import { useSessionMutation } from '../command';

interface Decision {
  readonly agentId: string;
  readonly requestId: string;
  readonly action: 'approve' | 'deny';
  readonly services: readonly string[];
  readonly githubConnection?: GithubConnectionApproval;
}

export function useAgentAccessDecision() {
  return useSessionMutation<Decision, AgentAccessRequest>({
    send: (input, { signal, idempotencyKey }) =>
      accessRequests.decide(
        input.agentId,
        input.requestId,
        input.action,
        idempotencyKey,
        input.services,
        signal,
        input.githubConnection,
      ),
  });
}
