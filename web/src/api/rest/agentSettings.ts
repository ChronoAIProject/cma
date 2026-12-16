import { ApiError, ProtocolError, type Cma } from '@cma/client';
import { agentPreferencesClient } from './agentPreferences';
import { isAgentUpdateReason, type AgentUpdateReason } from './agentUpdateProblem';
import type { AgentSettingsView, CmaWebClient } from '../client';

export class AgentSettingsError extends ApiError {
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
  return new AgentSettingsError(
    message,
    status,
    retryAfterMs,
    code && /^[a-z][a-z0-9_]{0,127}$/.test(code) ? code : undefined,
    isAgentUpdateReason(reason) ? reason : undefined,
    requestId,
  );
}

async function settings(read: () => Promise<AgentSettingsView>): Promise<AgentSettingsView> {
  try {
    return await read();
  } catch (cause) {
    if (cause instanceof ApiError)
      throw settingsError('Agent settings could not be loaded or updated.', cause);
    if (cause instanceof ProtocolError)
      throw new ProtocolError('Agent Manager returned invalid Agent settings.', { cause });
    throw cause;
  }
}

export function agentSettingsClient(
  sdk: Pick<
    Cma['agents'],
    'settings' | 'updateSettings' | 'models' | 'preferences' | 'updatePreferences'
  >,
): Pick<
  CmaWebClient,
  | 'readAgentSettings'
  | 'updateAgentSettings'
  | 'readAgentModels'
  | 'readAgentPreferences'
  | 'updateAgentPreferences'
> {
  const compatibility = { agentManager: true };
  return {
    ...agentPreferencesClient(sdk),
    readAgentModels: async (id, options) => {
      try {
        return (await sdk.models(id, { ...options, agentManager: true })).models;
      } catch (cause) {
        if (cause instanceof ApiError)
          throw settingsError('Available models could not be loaded.', cause);
        if (cause instanceof ProtocolError)
          throw new ProtocolError('Agent Manager returned an invalid model catalog.', { cause });
        throw cause;
      }
    },
    readAgentSettings: (id, options) =>
      settings(async () => {
        const value = await sdk.settings(id, { ...compatibility, ...options });
        if (value.model !== '' && !value.model.trim())
          throw new ProtocolError('Agent Manager returned invalid Agent settings.');
        return value;
      }),
    updateAgentSettings: (id, input, options) =>
      settings(() => sdk.updateSettings(id, input, { ...compatibility, ...options })),
  };
}
