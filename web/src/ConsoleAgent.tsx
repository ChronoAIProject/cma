import { useEffect } from 'react';
import { useCmaClient } from './api/context';
import { AgentControllerProvider } from './agent/AgentControllerProvider';
import { ConsoleContent } from './ConsoleContent';
import { AgentSurface } from './ConsolePages';
import type { ConsoleAgentProps } from './ConsoleTypes';
import { useConsoleNavigation } from './data/navigation';
import { leaveDeletedAgent, useConsoleAgentAccess } from './resources/consoleAgentAccess';
import { useConsoleScope } from './resources/useConsoleScope';
import { navigationAgent } from './shell/navigation';

/** Selects and authorizes the open Agent, then keeps its live state below the page layout. */
export function ConsoleAgent(props: ConsoleAgentProps) {
  const { user, route, onNavigate, authEpoch = 0, visible = true } = props;
  const { settlements, retirementPending = false, hierarchyRevision = 0 } = props;
  const selectedAgent = route.kind === 'agent' ? route.agentId : undefined;
  const client = useCmaClient();
  useEffect(() => {
    // Load the page code together with the Agent instead of after its access check.
    if (selectedAgent !== undefined) AgentSurface.preload();
  }, [selectedAgent]);
  const scopeClient = user.visitor ? undefined : client.resourceViews;
  const scope = useConsoleScope(scopeClient, user.id, route, visible);
  const access = useConsoleAgentAccess(
    client,
    selectedAgent,
    user.id,
    authEpoch,
    onNavigate,
    visible,
    scope.agentAuthority,
  );
  const { agentAccess, accessUncertain, personalAgentId } = access;
  const selectedRetired = personalAgentId && !accessUncertain ? props.selectedRetired : undefined;
  const hierarchy = useConsoleNavigation(
    client,
    hierarchyRevision,
    visible,
    settlements,
    route.kind === 'sandbox' ? route.sandboxId : agentAccess.personalLineage?.sandboxId,
  );
  return (
    <AgentControllerProvider
      client={client}
      agentId={personalAgentId}
      options={{
        viewerId: user.id,
        authEpoch,
        selectedRetired,
        suspended: accessUncertain || retirementPending,
        authorizedLineage: agentAccess.personalLineage,
        summary: navigationAgent(hierarchy.navigation, selectedAgent)?.agent,
        onHierarchyChange: hierarchy.refresh,
        onDeleted: () => leaveDeletedAgent(user.id, selectedAgent, onNavigate),
      }}
    >
      <ConsoleContent
        {...props}
        selectedRetired={selectedRetired}
        scope={scope}
        access={access}
        hierarchy={hierarchy}
      />
    </AgentControllerProvider>
  );
}
