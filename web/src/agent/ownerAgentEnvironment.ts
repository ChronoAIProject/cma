import type { AgentResourceState, AgentController } from './controllerTypes';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { agentHeaderMenu } from './headerActions';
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
  const currentSandbox = observed?.sandbox.id === detail.sandbox.id ? observed.sandbox : undefined;
  const parentSandbox = (observed?.stale === false ? currentSandbox : undefined) ?? detail.sandbox;
  const headerMenu = agentHeaderMenu(detail.status, readOnly ? undefined : permissions, {
    sandbox: currentSandbox,
    viewerId,
    stale: observed?.stale,
    busy: actionsBusy,
  });
  return { reviewEnvironment, currentSandbox, parentSandbox, headerMenu };
}
