import { useMemo } from 'react';
import { AgentComputerObservation } from './agent/environment/observation';
import type { AgentPanel } from './agent/AgentSidePanel';
import type { AgentDraft } from './agent/draft';
import type { User } from './auth/types';
import type { PrepareComputerReview } from './agent/environment/ComputerRecoveryActions';

export function useConsoleComputerObservation(
  { client, subject, agentId, authEpoch }: AgentComputerObservation['scope'],
  setPanel: (panel: AgentPanel) => void,
  openOperations: (opener?: HTMLButtonElement) => void,
) {
  return useMemo(
    () =>
      new AgentComputerObservation({ client, subject, agentId, authEpoch }, openOperations, () =>
        setPanel(undefined),
      ),
    [client, subject, agentId, authEpoch, openOperations, setPanel],
  );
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
