import { agentLifecycleConnectionTarget, githubRepositoryNeed } from './agents/lifecycle.js';
import { ProtocolError } from './errors.js';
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
  variant,
  type Output,
} from './schema.js';

const accessRequest = variant('agent_access_request', { id: text });
const serviceAccess = variant('agent_service_access', { id: text, services: array(text) });

function connectionTarget(value: unknown) {
  switch (record(value).type) {
    case 'agent_access_request':
      return accessRequest(value);
    case 'agent_service_access':
      return serviceAccess(value);
    default:
      return agentLifecycleConnectionTarget(value);
  }
}

function checkedAt(value: unknown) {
  const time = text(value);
  if (!Number.isFinite(Date.parse(time))) throw new ProtocolError('invalid observation time');
  return time;
}

function httpsUrl(value: unknown) {
  const raw = text(value);
  let url: URL;
  try {
    url = new URL(raw);
  } catch (cause) {
    throw new ProtocolError('invalid connection URL', { cause });
  }
  if (url.protocol !== 'https:' || url.username || url.password || url.search || url.hash) {
    throw new ProtocolError('unsafe connection URL');
  }
  return url.href;
}

const connection = object({
  id: text,
  label: text,
  checked_at: checkedAt,
  state: enumeration('active', 'inactive', 'revoked', 'unknown'),
  account: optional(object({ login: text, account_key: text })),
  source: enumeration('personal', 'organization', 'unknown'),
  reported_scopes: nullable(array(text)),
  observed_scopes: nullable(array(text)),
  manage_url: optional(httpsUrl),
});

const resourceCheckStatus = enumeration('not_checked', 'verified', 'unavailable', 'unknown');

export const githubConnectionFacts = object({
  target: connectionTarget,
  checked_at: checkedAt,
  inventory: object({
    status: enumeration('complete', 'unavailable', 'limit_exceeded'),
    connections: array(connection),
  }),
  binding: object({
    state: enumeration('unselected', 'applied', 'applying', 'unknown'),
    applied_connection_id: optional(text),
    pending_connection_id: optional(text),
    scope_revision: optional(integer),
    credential_generation: optional(integer),
    request_id: optional(text),
    last_verified_at: optional(checkedAt),
  }),
  assessment: optional(
    object({
      connection_id: text,
      operation: githubRepositoryNeed,
      scope_status: enumeration('satisfied', 'insufficient', 'unknown', 'unsupported'),
      missing_capabilities: array(githubRepositoryNeed),
      accepted_scope_sets: array(array(text)),
      repository_status: resourceCheckStatus,
      reference_status: resourceCheckStatus,
      checked_at: checkedAt,
    }),
  ),
  actions: object({
    can_preview: boolean,
    can_approve_exact_connection: boolean,
    can_replace_retained_task_connection: boolean,
    manage_url: optional(httpsUrl),
    new_connection: optional(object({ mode: enumeration('hosted', 'console'), url: httpsUrl })),
  }),
});
export type GitHubConnectionFacts = Output<typeof githubConnectionFacts>;

/** Decode only the additive fields. Existing callers retain their legacy fallback. */
export const repositoryAccessProjection = object({ ux_v1: optional(githubConnectionFacts) });
export type RepositoryAccessProjection = Output<typeof repositoryAccessProjection>;
