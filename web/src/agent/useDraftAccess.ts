import { useEffect, useRef } from 'react';
import type { AgentAccessValue } from '../resources/agentAccess';
import type { AuthorizedRead } from '../data/authorizedTypes';
import { agentDraftCleanupPending, clearAgentDrafts } from '../state/agentDrafts';

export function useDraftAccess(
  owner: string,
  agentId: string | undefined,
  access: AuthorizedRead<AgentAccessValue>,
  deleted: boolean,
) {
  const cleared = useRef({ owner, agents: new Set<string>() });
  useEffect(() => {
    if (cleared.current.owner !== owner) cleared.current = { owner, agents: new Set() };
    if (!agentId) return;
    const id = agentId;
    const detail = access.status === 'ready' ? access.value.detail : undefined;
    if (detail && detail.id !== agentId) return;
    const unavailable = deleted || detail?.status === 'deleted';
    const lost =
      unavailable ||
      (access.status === 'error' && !access.transient) ||
      detail?.access === 'shared';
    if (!lost && detail) cleared.current.agents.delete(agentId);
    if (cleared.current.agents.has(agentId)) return;
    let retry: number | undefined;
    const clean = () => {
      try {
        if (lost || agentDraftCleanupPending(owner, id)) {
          clearAgentDrafts(owner, id);
          if (lost) cleared.current.agents.add(id);
        }
      } catch {
        retry = window.setTimeout(clean, 500);
      }
    };
    clean();
    return () => window.clearTimeout(retry);
  }, [owner, agentId, access, deleted]);
}
