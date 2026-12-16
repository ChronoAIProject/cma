import { taskTemplate } from './task-template.js';
import type { ResolvedConfig } from '../config.js';
import {
  readJsonBody,
  requestDecoded,
  type OperationOptions,
  type RequestOptions,
} from '../http.js';
import { ProtocolError } from '../errors.js';
import { command, identity, input, read, segment, type CommandOptions } from '../resources.js';
import { agent } from './types.js';
import { sandboxQuotaUsage } from '../instances/capacity.js';
import {
  array,
  boolean,
  enumeration,
  integer,
  nullable,
  object,
  optional,
  positiveInteger,
  tagged,
  text,
  variant,
  type Output,
} from '../schema.js';

export const githubRepositoryNeed = enumeration(
  'public_repository_write',
  'private_repository_read',
);

export const agentLifecycleCreateRequest = object({
  name: text,
  title_mode: optional(enumeration('automatic', 'named')),
  initial_message: optional(text),
  template: optional(taskTemplate),
  desktop: optional(boolean),
  machine_included: optional(boolean),
  workspace_id: optional(text),
  sandbox_id: optional(text),
  image: optional(object({ id: text, version: optional(text) })),
  repository: optional(
    object({
      url: text,
      ref: optional(text),
      operation: optional(githubRepositoryNeed),
      connection_id: optional(text),
    }),
  ),
  profile: optional(
    object({
      model: optional(text),
      reasoning_effort: optional(enumeration('minimal', 'low', 'medium', 'high', 'x_high')),
      permission_mode: optional(enumeration('guarded', 'autonomous')),
      system_prompt: optional(text),
      skills: optional(array(object({ id: text, version: optional(text) }))),
      permissions: optional(object({ services: optional(array(text)) })),
    }),
  ),
});
/** Inline configuration; omitted image and profile options use deployment defaults. */
export type AgentLifecycleCreateRequest = Output<typeof agentLifecycleCreateRequest>;

export const agentLifecycleCreateReceipt = object({
  id: nonemptyId,
  status: enumeration('provisioning'),
});
const agentManagerCreateReceipt = object({
  id: nonemptyId,
  status: enumeration('provisioning', 'queued', 'running', 'waiting_for_connection'),
});
const readyCreateReceipt = object({
  id: nonemptyId,
  status: enumeration('ready'),
  agent_id: nonemptyId,
});
const failedCreateReceipt = object({
  id: nonemptyId,
  status: enumeration('failed'),
});
/** Durable admission receipt. Poll the operation before opening its Agent. */
export type AgentLifecycleCreateReceipt = Output<typeof agentLifecycleCreateReceipt>;

export const agentLifecycleConnectionTarget = tagged({
  sandbox_profile: variant('sandbox_profile', {
    profile: object({ id: nonemptyId, revision: positiveInteger }),
  }),
  sandbox: variant('sandbox', { id: nonemptyId }),
  workspace: variant('workspace', { id: nonemptyId }),
  agent: variant('agent', { id: nonemptyId }),
  launch: variant('launch', { id: nonemptyId }),
});

function nonemptyId(value: unknown) {
  const id = text(value);
  if (!id) throw new ProtocolError('resource identity is empty');
  return id;
}
/** Owner-bound target for a service connection recovery flow. */
export type AgentLifecycleConnectionTarget = Output<typeof agentLifecycleConnectionTarget>;

export const agentLifecycleEvent = object({
  sequence: integer,
  phase: text,
  status: text,
  message: text,
  occurred_at: text,
});
export type AgentLifecycleEvent = Output<typeof agentLifecycleEvent>;

export const agentLifecycleFailure = object({
  code: enumeration('sandbox_limit_reached'),
  limit: integer,
  live: integer,
  quota_usage: optional(sandboxQuotaUsage),
});
export type AgentLifecycleFailure = Output<typeof agentLifecycleFailure>;

export const repositoryAccessRefusal = enumeration(
  'verification_unavailable',
  'insufficient_scope',
  'missing_connection',
  'repository_unavailable',
  'reference_unavailable',
  'runtime_unsupported',
);
export type RepositoryAccessRefusal = Output<typeof repositoryAccessRefusal>;

export const repositoryScopeRepair = object({
  connection_id: text,
  operation: githubRepositoryNeed,
  required_scope: enumeration('public_repo', 'repo'),
  manage_url: text,
});
export type RepositoryScopeRepair = Output<typeof repositoryScopeRepair>;

export const agentLifecycleOperation = object({
  callback_url: optional(nullable(text)),
  id: text,
  accepted_at: optional((value) => {
    const time = text(value);
    if (!Number.isFinite(Date.parse(time))) throw new ProtocolError('invalid acceptance time');
    return time;
  }),
  status: enumeration('queued', 'running', 'waiting_for_connection', 'succeeded', 'failed'),
  phase: text,
  agent_id: optional(text),
  error: optional(text),
  failure: optional(agentLifecycleFailure),
  events: array(agentLifecycleEvent),
  connection: optional(
    object({
      services: array(text),
      target: agentLifecycleConnectionTarget,
      repository_access: optional(repositoryAccessRefusal),
      repository_scope_repair: optional(repositoryScopeRepair),
    }),
  ),
});
/** Phase readiness is separate from the terminal operation status. */
export type AgentLifecycleOperation = Output<typeof agentLifecycleOperation>;

export interface AgentLifecycleOptions extends OperationOptions {
  readonly agentManager?: boolean;
  readonly decodeFailure?: RequestOptions['decodeFailure'];
}

function lifecycleOptions(options: AgentLifecycleOptions): RequestOptions {
  return {
    ...options,
    ...(options.agentManager ? ({ cache: 'no-store', credentials: 'same-origin' } as const) : {}),
  };
}

export function createAgentLifecycle(
  config: ResolvedConfig,
  body: AgentLifecycleCreateRequest,
  options: CommandOptions & AgentLifecycleOptions,
) {
  const path = options.agentManager ? '/api/agent-manager/v1/agents' : '/api/v1/agents';
  const request = {
    ...lifecycleOptions(options),
    ...command(options),
    method: 'POST',
    body: input(agentLifecycleCreateRequest, body),
  };
  if (!options.agentManager)
    return read(config, path, agentLifecycleCreateReceipt, { ...request, expectedStatus: 202 });
  return requestDecoded<
    Output<
      typeof agentManagerCreateReceipt | typeof readyCreateReceipt | typeof failedCreateReceipt
    >
  >(
    config,
    path,
    { ...request, expectedStatus: [200, 202] },
    async (response, signal) => {
      const receipt = await readJsonBody(response, signal);
      return response.status === 200
        ? readyCreateReceipt(receipt)
        : agentManagerCreateReceipt(receipt);
    },
    (status, body) => {
      if (
        (status === 409 || status === 429) &&
        typeof body === 'object' &&
        body !== null &&
        'status' in body &&
        body.status === 'failed'
      )
        return failedCreateReceipt(body);
    },
  );
}

export function readAgentLifecycle(
  config: ResolvedConfig,
  id: string,
  options: AgentLifecycleOptions,
) {
  const prefix = options.agentManager ? '/api/agent-manager/v1' : '/api/v1';
  const parse = identity(agentLifecycleOperation, id);
  return requestDecoded(
    config,
    `${prefix}/agent-lifecycle/${segment(id)}`,
    { ...lifecycleOptions(options), expectedStatus: 200 },
    async (response, signal) => {
      const operation = parse(await readJsonBody(response, signal));
      if (
        (operation.status === 'waiting_for_connection' && !operation.connection) ||
        (operation.status === 'succeeded' && !operation.agent_id)
      )
        throw new ProtocolError('Agent Manager returned an invalid lifecycle operation.');
      // The response dates this observation even when its event history did not change.
      const responseTime = Date.parse(response.headers.get('date') ?? '');
      return Number.isFinite(responseTime) ? { ...operation, responseTime } : operation;
    },
  );
}

export function cancelAgentLifecycle(
  config: ResolvedConfig,
  id: string,
  options: OperationOptions,
) {
  return read(
    config,
    `/api/v1/agent-lifecycle/${segment(id)}/cancel`,
    identity(agentLifecycleOperation, id),
    {
      ...options,
      method: 'POST',
    },
  );
}

export function recoverAgentWorktree(config: ResolvedConfig, id: string, options: CommandOptions) {
  return read(config, `/api/v1/agents/${segment(id)}/recover-worktree`, identity(agent, id), {
    ...command(options),
    method: 'POST',
    expectedStatus: 202,
  });
}
