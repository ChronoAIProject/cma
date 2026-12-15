import { ApiError, ProtocolError, type Cma } from '@cma/client';
import { isAgentUpdateReason, type AgentUpdateReason } from './agentUpdateProblem';
import type { AgentPreferencesView, CmaWebClient } from '../client';

export class AgentPreferencesError extends ApiError {
  constructor(
    message: string,
    status: number,
    retryAfterMs?: number,
    code?: string,
    reason?: AgentUpdateReason,
    requestId?: string,
  ) {
    super(status, message, code, requestId, retryAfterMs, { settings_update_reason: reason });
  }
}

function settingsError(message: string, problem: ApiError) {
  const { status, code, requestId, retryAfterMs } = problem;
  const reason = problem.extensions.settings_update_reason;
  return new AgentPreferencesError(
    message,
    status,
    retryAfterMs,
    code && /^[a-z][a-z0-9_]{0,127}$/.test(code) ? code : undefined,
    isAgentUpdateReason(reason) ? reason : undefined,
    requestId,
  );
}

async function preferences(
  read: () => Promise<AgentPreferencesView>,
): Promise<AgentPreferencesView> {
  try {
    return await read();
  } catch (cause) {
    if (cause instanceof ApiError)
      throw settingsError('Agent preferences could not be loaded or updated.', cause);
    if (cause instanceof ProtocolError)
      throw new ProtocolError('Agent Manager returned invalid Agent preferences.', { cause });
    throw cause;
  }
}

export function agentPreferencesClient(
  sdk: Pick<Cma['agents'], 'preferences' | 'updatePreferences'>,
): Pick<CmaWebClient, 'readAgentPreferences' | 'updateAgentPreferences'> {
  const compatibility = { settingsReasons: true };
  return {
    readAgentPreferences: (id, options) =>
      preferences(() => sdk.preferences(id, { ...compatibility, ...options })),
    updateAgentPreferences: (id, input, options) =>
      preferences(() => sdk.updatePreferences(id, input, { ...compatibility, ...options })),
  };
}
