import { useMemo, type RefObject } from 'react';
import { AgentComputerObservation } from './agent/environment/observation';
import { useAgentPanel } from './agent/useAgentPanel';
import type { AgentDraft } from './agent/draft';
import type { User } from './auth/types';
import type { PrepareComputerReview } from './agent/environment/ComputerRecoveryActions';
import type { SandboxResourceAvailability } from './agent/sandboxInput';

export function useConsoleComputer(
  { client, subject, agentId, authEpoch }: AgentComputerObservation['scope'],
  surface: RefObject<HTMLElement | null>,
  { desktop, accessConfirmed }: { readonly desktop: boolean; readonly accessConfirmed: boolean },
) {
  const { setPanel, openOperations, ...panel } = useAgentPanel(subject, agentId, surface, desktop);
  const computerObservation = useMemo(
    () =>
      new AgentComputerObservation(
        { client, subject, agentId, authEpoch },
        openOperations,
        () => setPanel(undefined),
        panel.openFiles,
      ),
    [client, subject, agentId, authEpoch, openOperations, setPanel, panel.openFiles],
  );
  return {
    ...panel,
    panel: accessConfirmed ? panel.panel : undefined,
    setPanel,
    openOperations,
    computerObservation,
  };
}

export function computerAvailability(
  {
    accessUncertain,
    sharedPanel,
  }: { readonly accessUncertain: boolean; readonly sharedPanel: boolean },
  availability: SandboxResourceAvailability,
): SandboxResourceAvailability | undefined {
  if (sharedPanel) return undefined;
  if (accessUncertain)
    return { state: 'checking', notice: 'Agent access is being checked. Live resources are held.' };
  return availability;
}

export function prepareComputerReview(
  draft: AgentDraft,
  user: User,
  agentId: string | undefined,
  allowed: boolean,
): PrepareComputerReview | undefined {
  if (user.visitor || !allowed || agentId === undefined || !draft.importText) return;
  return (text, permitted) =>
    draft.importText?.({ owner: user.id, agentId, text }, permitted)?.verify() === true;
}
