import { ApiError, ProtocolError, type Cma } from '@cma/client';
import type { AgentSkillsView, CmaWebClient } from '../client';

export class AgentSkillsError extends ApiError {
  constructor(
    message: string,
    status: number,
    retryAfterMs?: number,
    code?: string,
    requestId?: string,
  ) {
    super(status, message, code, requestId, retryAfterMs);
  }
}

async function skillStatus(read: Promise<AgentSkillsView>): Promise<AgentSkillsView> {
  try {
    const value = await read;
    if (
      value.items.length > 256 ||
      value.items.some((item) => !item.id.trim() || !item.version.trim()) ||
      new Set(value.items.map((item) => item.id)).size !== value.items.length ||
      (!value.pending && value.items.some((item) => item.status === 'pending'))
    )
      throw new ProtocolError('Contradictory Agent skill status.');
    return value;
  } catch (error) {
    if (error instanceof ApiError)
      throw new AgentSkillsError(
        'Agent skills are unavailable.',
        error.status,
        error.retryAfterMs,
        error.code,
        error.requestId,
      );
    if (error instanceof ProtocolError)
      throw new ProtocolError('Agent Manager returned invalid skill status.', { cause: error });
    throw error;
  }
}

const requestPolicy = { cache: 'no-store', redirect: 'error' } as const;

export function agentSkillsClient(
  agents: Pick<Cma['agents'], 'skills' | 'installSkill'>,
): Pick<CmaWebClient, 'readAgentSkills' | 'installAgentSkill'> {
  return {
    readAgentSkills: (id, options) =>
      skillStatus(agents.skills(id, { ...options, ...requestPolicy })),
    installAgentSkill: (id, skill, options) =>
      skillStatus(
        agents.installSkill(
          id,
          { id: skill.id, version: skill.version },
          {
            ...options,
            ...requestPolicy,
          },
        ),
      ),
  };
}
