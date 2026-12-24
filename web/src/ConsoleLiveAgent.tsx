import { useEffect, type ComponentProps, type ReactNode } from 'react';
import { useLiveAgent } from './agent/AgentControllerProvider';
import { AgentOpening } from './agent/AgentOpening';
import { AgentSidePanel } from './agent/AgentSidePanel';
import { desktopResumeRefresh } from './agent/DesktopWorkspace';
import { computerAvailability } from './ConsoleComputer';
import { AgentSurface } from './ConsolePages';
import type { useConsoleAgentAccess } from './resources/consoleAgentAccess';
import { useRouteModule } from './routing/useRouteModule';

type Access = ReturnType<typeof useConsoleAgentAccess>;

/** The open conversation. It renders with each streamed update. */
export function LiveAgentSurface({
  opening = <AgentOpening />,
  ...props
}: Omit<ComponentProps<typeof AgentSurface>, 'controller'> & {
  /** Shown while the page code loads. */
  readonly opening?: ReactNode;
}) {
  const controller = useLiveAgent();
  const page = useRouteModule(AgentSurface);
  return page ? <page.default {...props} controller={controller} /> : opening;
}

/** The files and Computer panel for the open conversation. */
export function LiveAgentPanel({
  access,
  viewerId,
  ...panel
}: Omit<
  ComponentProps<typeof AgentSidePanel>,
  | 'conversation'
  | 'controlReady'
  | 'historyLoading'
  | 'onRefreshDesktopDetail'
  | 'onStopForControl'
  | 'resourceAvailability'
> & { readonly access: Access; readonly viewerId: string }) {
  const agent = useLiveAgent();
  const ready = agent.state.status === 'ready' ? agent.state : undefined;
  return (
    <AgentSidePanel
      {...panel}
      viewerId={viewerId}
      onRefreshDesktopDetail={desktopResumeRefresh(
        agent,
        access.personalAgentId,
        viewerId,
        panel.detail,
      )}
      onStopForControl={agent.interruptForControl}
      resourceAvailability={computerAvailability(access, agent.resourceAvailability)}
      conversation={ready?.conversation}
      historyLoading={ready?.historyLoading || Boolean(ready?.historyUnavailable)}
      controlReady={agent.controlBaselineReady}
    />
  );
}

/** Clears a saved draft once the journal shows that its command was accepted. */
export function AgentDraftReconciliation({
  accessUncertain,
  recoveryBlocked,
}: {
  readonly accessUncertain: boolean;
  readonly recoveryBlocked?: boolean;
}) {
  const { state } = useLiveAgent();
  useEffect(() => {
    if (!accessUncertain && state.status === 'ready') state.v2?.journal.reconcileDraft();
  }, [accessUncertain, state, recoveryBlocked]);
  return null;
}
