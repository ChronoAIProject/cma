import { useEffect, type ComponentProps } from 'react';
import { useOpenController } from './agent/AgentControllerProvider';
import { useLiveAgent } from './agent/live';
import { AgentSidePanel } from './agent/AgentSidePanel';
import { desktopResumeRefresh } from './agent/DesktopWorkspace';
import { computerAvailability } from './ConsoleComputer';
import { AgentSurface } from './ConsolePages';
import type { useConsoleAgentAccess } from './resources/consoleAgentAccess';

type Access = ReturnType<typeof useConsoleAgentAccess>;

/** The open conversation. It renders with each streamed update. */
export function LiveAgentSurface(props: Omit<ComponentProps<typeof AgentSurface>, 'controller'>) {
  return <AgentSurface {...props} controller={useOpenController()} />;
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
  | 'stop'
  | 'resourceAvailability'
> & { readonly access: Access; readonly viewerId: string }) {
  const agent = useOpenController();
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
      stop={agent.stop}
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
  const state = useLiveAgent((live) => live.state);
  useEffect(() => {
    if (!accessUncertain && state.status === 'ready') state.v2?.journal.reconcileDraft();
  }, [accessUncertain, state, recoveryBlocked]);
  return null;
}
