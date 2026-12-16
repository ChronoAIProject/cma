import { useEffect, useRef } from 'react';
import type { AgentLifecycleOperationView } from '../api/client';
import type { AgentDetail } from '../api/types';
import type { PreparationDraftBinding } from '../state/preparationDraftStorage';
import type { AppRoute } from '../routing/routes';
import type { TaskHomeOverview } from './TaskHomeLayout';

export function useTaskSetupNavigation({
  agent,
  operation,
  prepareTransport,
  bindAgent,
  bindDraft,
  retain,
  navigate,
}: {
  readonly agent: AgentDetail | undefined;
  readonly operation: AgentLifecycleOperationView | undefined;
  readonly prepareTransport: () => void;
  readonly bindAgent: (agentId: string) => boolean;
  readonly bindDraft: (binding: PreparationDraftBinding) => boolean;
  readonly retain: TaskHomeOverview['onSetupHandoff'];
  readonly navigate: (route: AppRoute) => void;
}) {
  const opened = useRef<string>(undefined);
  const composer = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!agent || !operation || opened.current === operation.id) return;
    if (
      !bindDraft({
        operationId: operation.id,
        agentId: agent.id,
        sandboxId: agent.sandbox.id,
        workspaceId: agent.workspace.id,
        worktreeId: agent.worktree.id,
      }) ||
      !bindAgent(agent.id)
    )
      return;
    opened.current = operation.id;
    prepareTransport();
    retain?.(operation, composer.current?.getBoundingClientRect().height);
    navigate({ kind: 'agent', agentId: agent.id });
  }, [agent, bindAgent, bindDraft, navigate, operation, prepareTransport, retain]);
  return composer;
}
