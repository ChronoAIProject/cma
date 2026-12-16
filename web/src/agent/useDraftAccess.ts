import { useEffect, useRef } from 'react';
import type { AgentAccessValue } from '../resources/agentAccess';
import type { AuthorizedRead } from '../data/authorizedTypes';
import { clearAgentDrafts } from './draftStorage';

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
    const detail = access.status === 'ready' ? access.value.detail : undefined;
    if (detail && detail.id !== agentId) return;
    const unavailable = deleted || detail?.status === 'deleted';
    const lost =
      unavailable ||
      (access.status === 'error' && !access.transient) ||
      detail?.access === 'shared';
    if (!lost) {
      if (detail) cleared.current.agents.delete(agentId);
      return;
    }
    if (cleared.current.agents.has(agentId)) return;
    cleared.current.agents.add(agentId);
    try {
      clearAgentDrafts(owner, agentId);
    } catch {
      // A storage failure cannot grant access to the draft.
    }
  }, [owner, agentId, access, deleted]);
}
