import type { AgentResourceState, AgentController } from './controllerTypes';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { agentHeaderMenu } from './headerActions';
import { currentSandboxLifecycle } from './retiredPresentation';
import { setupEnvironmentRoute } from './setupEnvironment';

export function ownerAgentEnvironment(
  detail: Extract<AgentResourceState, { status: 'ready' }>['detail'],
  viewerId: string | undefined,
  readOnly: boolean,
  observed: AgentController['progressObservation'],
  permissions: AgentSurfaceProps['permissions'],
  actionsBusy: boolean,
  onNavigate: AgentSurfaceProps['onNavigate'],
) {
  const setupRoute = setupEnvironmentRoute(
    detail.status,
    detail.sandbox.id,
    viewerId,
    !readOnly && permissions?.deleteSandbox === true,
    observed,
  );
  const reviewEnvironment = setupRoute ? () => onNavigate(setupRoute) : undefined;
  const currentSandbox = currentSandboxLifecycle(observed, detail.sandbox.id, viewerId);
  const headerMenu = agentHeaderMenu(detail.status, readOnly ? undefined : permissions, {
    sandbox: currentSandbox,
    viewerId,
    stale: observed?.stale,
    busy: actionsBusy,
  });
  return { reviewEnvironment, currentSandbox, headerMenu };
}
