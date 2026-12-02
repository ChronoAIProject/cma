import {
  array,
  boolean,
  enumeration,
  integer,
  nullable,
  object,
  optional,
  record,
  text,
  type Output,
} from './schema.js';

export const environmentFeature = object({
  state: enumeration(
    'available',
    'unsupported',
    'not_enabled',
    'forbidden',
    'temporarily_unavailable',
  ),
  reason: text,
  scope: text,
  writable: boolean,
});

const recoveryState = enumeration('available', 'unavailable', 'unknown');
const recoveryPlan = object({
  schema_revision: integer,
  agent_id: text,
  subject_scope: enumeration('owner', 'viewer', 'agent_owner'),
  binding: text,
  permission_revision: integer,
  task_policy_revision: text,
  runtime_incarnation: nullable(text),
  observed_at: text,
  revalidate_at: nullable(text),
  access_revalidate_at: nullable(text),
  screen: enumeration('agent_browser', 'desktop', 'none', 'unknown'),
  control: recoveryState,
  enable: recoveryState,
  actions: array(
    object({
      kind: enumeration(
        'open_screen',
        'enable_browser',
        'take_control',
        'recheck',
        'manual_review',
      ),
      entry: array(text),
      required_authority: text,
      effects: text,
      completion_check: text,
    }),
  ),
});

function optionalRecovery(value: unknown): ComputerRecoveryPlan | undefined {
  if (value === undefined) return;
  if (record(value).schema_revision === 1) return recoveryPlan(value);
}

export type ComputerRecoveryPlan = Output<typeof recoveryPlan>;

export const agentEnvironment = object({
  agent_id: text,
  policy_revision: integer,
  runtime_incarnation: nullable(text),
  revalidate_at: nullable(text),
  access_revalidate_at: optional(nullable(text)),
  files: environmentFeature,
  file_rename: optional(boolean),
  operation_output: environmentFeature,
  browser: environmentFeature,
  replay: environmentFeature,
  control: environmentFeature,
  recovery: optionalRecovery,
});

export type AgentEnvironment = Output<typeof agentEnvironment>;
export type EnvironmentFeature = Output<typeof environmentFeature>;
