import type { ResolvedConfig } from '../config.js';
import type { OperationOptions } from '../http.js';
import { ProtocolError } from '../errors.js';
import { array, boolean, object, text, type Output } from '../schema.js';
import { read, segment } from '../resources.js';

const agentModel = object({
  id: (value) => {
    const id = text(value);
    if (!id.trim() || id.length > 256) throw new ProtocolError('invalid model ID');
    return id;
  },
  label: (value) => {
    const label = text(value);
    if (!label.trim()) throw new ProtocolError('invalid model label');
    return label;
  },
  available: boolean,
});
/** An admitted model; available also reflects the Agent's current runtime support. */
export type AgentModel = Output<typeof agentModel>;
const agentModels = object({
  models: (value) => {
    if (!Array.isArray(value) || value.length > 2000)
      throw new ProtocolError('invalid model catalog length');
    const models = array(agentModel)(value);
    if (new Set(models.map((model) => model.id)).size !== models.length)
      throw new ProtocolError('duplicate model ID');
    return models;
  },
});
export type AgentModels = Output<typeof agentModels>;

export interface AgentModelsOptions extends OperationOptions {
  readonly agentManager?: boolean;
}

export function listAgentModels(config: ResolvedConfig, id: string, options: AgentModelsOptions) {
  return read(config, `/api/v1/agents/${segment(id)}/models`, agentModels, {
    ...options,
    ...(options.agentManager ? ({ cache: 'no-store', credentials: 'same-origin' } as const) : {}),
  });
}
