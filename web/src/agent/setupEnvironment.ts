import type { AgentStatus, SandboxDetail } from '../api/types';

export function setupEnvironmentRoute(
  status: AgentStatus,
  sandboxId: string,
  viewerId: string | undefined,
  mayDelete: boolean,
  observation?: { readonly sandbox: SandboxDetail; readonly stale: boolean },
) {
  const sandbox = observation?.sandbox;
  if (
    status !== 'starting' ||
    !mayDelete ||
    viewerId === undefined ||
    sandbox === undefined ||
    observation?.stale !== false ||
    sandbox.id !== sandboxId ||
    sandbox.owner !== viewerId ||
    sandbox.status !== 'provisioning'
  )
    return undefined;
  return { kind: 'sandbox', sandboxId: sandbox.id } as const;
}
