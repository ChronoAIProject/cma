import {
  ProtocolError,
  TransportError,
  agentLifecycleFailure,
  repositoryAccessRefusal,
  repositoryScopeRepair,
} from '@cma/client';
import type { ConnectionTarget } from '../../connections/client';
import type {
  AgentLifecycleOperationView,
  ReadOptions,
  RepositoryRecoverySelection,
} from '../client';
import { BusinessReadError, readBusinessProblem } from './businessReadProblem';

export async function lifecycleOperation(
  operationId: string,
  options?: ReadOptions,
  command?: RepositoryRecoverySelection,
): Promise<AgentLifecycleOperationView> {
  const response = await fetch(
    `/api/agent-manager/v1/agent-lifecycle/${encodeURIComponent(operationId)}${command ? '/verify-repository' : ''}`,
    {
      credentials: 'same-origin',
      cache: 'no-store',
      signal: options?.signal,
      ...(command && {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(command),
      }),
    },
  ).catch((error: unknown) => {
    options?.signal?.throwIfAborted();
    if (error instanceof TypeError)
      throw new TransportError('Agent lifecycle status could not be reached.', {
        cause: error,
      });
    throw error;
  });
  if (!response.ok)
    throw new BusinessReadError(await readBusinessProblem(response, options?.signal));
  const value = (await response.json().catch((error: unknown) => {
    options?.signal?.throwIfAborted();
    if (error instanceof SyntaxError)
      throw new ProtocolError('Agent Manager returned an invalid lifecycle operation.');
    if (error instanceof TypeError)
      throw new TransportError('Agent lifecycle status could not be read.', { cause: error });
    throw error;
  })) as AgentLifecycleOperationView;
  if (
    !value ||
    typeof value !== 'object' ||
    value.id !== operationId ||
    (value.repository_wait_token !== undefined &&
      (value.status !== 'waiting_for_connection' ||
        typeof value.repository_wait_token !== 'string' ||
        !/^[a-f0-9]{64}$/.test(value.repository_wait_token))) ||
    (value.accepted_at !== undefined &&
      (typeof value.accepted_at !== 'string' || !Number.isFinite(Date.parse(value.accepted_at)))) ||
    !['queued', 'running', 'waiting_for_connection', 'succeeded', 'failed'].includes(
      value.status,
    ) ||
    typeof value.phase !== 'string' ||
    !Array.isArray(value.events) ||
    (value.connection !== undefined &&
      (!value.connection ||
        typeof value.connection !== 'object' ||
        !Array.isArray(value.connection.services) ||
        !value.connection.services.every((service) => typeof service === 'string') ||
        !isConnectionTarget(value.connection.target))) ||
    (value.status === 'waiting_for_connection' && value.connection === undefined) ||
    (value.status === 'succeeded' && (typeof value.agent_id !== 'string' || !value.agent_id))
  )
    throw new ProtocolError('Agent Manager returned an invalid lifecycle operation.');
  if (value.connection?.repository_access !== undefined)
    repositoryAccessRefusal(value.connection.repository_access);
  if (value.connection?.repository_scope_repair !== undefined)
    repositoryScopeRepair(value.connection.repository_scope_repair);
  if (value.failure !== undefined) agentLifecycleFailure(value.failure);
  return value;
}

export function isConnectionTarget(value: unknown): value is ConnectionTarget {
  if (typeof value !== 'object' || value === null) return false;
  const candidate = value as { type?: unknown; id?: unknown; profile?: unknown };
  if (
    (candidate.type === 'sandbox' ||
      candidate.type === 'workspace' ||
      candidate.type === 'agent' ||
      candidate.type === 'launch' ||
      candidate.type === 'agent_access_request') &&
    typeof candidate.id === 'string' &&
    candidate.id.length > 0
  )
    return true;
  if (
    candidate.type !== 'sandbox_profile' ||
    typeof candidate.profile !== 'object' ||
    candidate.profile === null
  )
    return false;
  const profile = candidate.profile as { id?: unknown; revision?: unknown };
  return (
    typeof profile.id === 'string' &&
    profile.id.length > 0 &&
    typeof profile.revision === 'number' &&
    Number.isSafeInteger(profile.revision) &&
    profile.revision > 0
  );
}
