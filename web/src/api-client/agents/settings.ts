import type { ResolvedConfig } from '../config.js';
import type { OperationOptions } from '../http.js';
import { ProtocolError } from '../errors.js';
import { boolean, object, optional, text, type Output } from '../schema.js';
import { permissionLevel, thinkingEffort } from '../profiles/types.js';
import { command, input, read, segment, type CommandOptions } from '../resources.js';

const model = (value: unknown) => {
  const result = text(value);
  if (
    result.length === 0 ||
    new TextEncoder().encode(result).length > 256 ||
    result.trim() !== result ||
    /\p{Cc}/u.test(result)
  )
    throw new ProtocolError(
      'expected a nonempty model of at most 256 bytes without control characters',
    );
  return result;
};
const updateAgentSettings = object({
  model,
  reasoning_effort: thinkingEffort,
  permission_mode: permissionLevel,
});
/** Absolute settings for an idle Agent; all fields must be supplied. */
export type UpdateAgentSettingsRequest = Output<typeof updateAgentSettings>;
const settingFields = {
  // Historical profiles may delegate model choice to the runtime (empty string).
  model: (value: unknown) => (value === '' ? value : model(value)),
  reasoning_effort: thinkingEffort,
  permission_mode: permissionLevel,
};
const agentSettings = object({
  ...settingFields,
  pending: boolean,
});
const historicalSettings = object({ ...settingFields, pending: optional(boolean) });
const updatedSettings = object({ ...settingFields, model, pending: boolean });
const historicalUpdatedSettings = object({
  ...settingFields,
  model,
  pending: optional(boolean),
});

export interface AgentSettingsOptions extends OperationOptions {
  readonly agentManager?: boolean;
}

function settingsRoute(id: string, agentManager?: boolean) {
  const prefix = agentManager ? '/api/agent-manager/v1' : '/api/v1';
  return `${prefix}/agents/${segment(id)}/settings`;
}
/** Desired settings; pending means runtime acknowledgement is still outstanding. */
export type AgentSettings = Output<typeof agentSettings>;
export function readAgentSettings(
  config: ResolvedConfig,
  id: string,
  options: AgentSettingsOptions,
) {
  return read(
    config,
    settingsRoute(id, options.agentManager),
    options.agentManager ? historicalSettings : agentSettings,
    {
      ...options,
      cache: 'no-store',
      credentials: 'same-origin',
      legacyProblem: options.agentManager,
    },
  );
}
export function changeAgentSettings(
  config: ResolvedConfig,
  id: string,
  body: UpdateAgentSettingsRequest,
  options: CommandOptions & AgentSettingsOptions,
) {
  const keyed = command(options);
  const headers = new Headers(keyed.headers);
  if (options.agentManager) headers.set('Prefer', 'cma-settings-reasons');
  return read(
    config,
    settingsRoute(id, options.agentManager),
    options.agentManager ? historicalUpdatedSettings : updatedSettings,
    {
      ...keyed,
      headers,
      method: 'PATCH',
      body: input(updateAgentSettings, body),
      cache: 'no-store',
      credentials: 'same-origin',
      legacyProblem: options.agentManager,
    },
  );
}
