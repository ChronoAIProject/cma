import { useEffect, useRef } from 'react';
import type { AgentAccessValue } from '../resources/agentAccess';
import type { AuthorizedRead } from '../data/authorizedTypes';
import { clearDeletedAgentDraft, clearOwnerDrafts } from './draftStorage';
import { hasLegacyAgentDraft } from '../state/legacyDrafts';
import { retainAgentDraftOwner } from './draftIdentity';

export function useDraftAccess(
  owner: string,
  agentId: string | undefined,
  access: AuthorizedRead<AgentAccessValue>,
  deleted: boolean,
) {
  const prior = useRef({ owner, personal: new Set<string>() });
  const detail = access.status === 'ready' ? access.value.detail : undefined;
  const confirmedDeleted =
    (!detail || detail.id === agentId) && (deleted || detail?.status === 'deleted');
  useEffect(() => {
    if (agentId && confirmedDeleted) clearDeletedAgentDraft(owner, agentId);
  }, [owner, agentId, confirmedDeleted]);
  useEffect(() => {
    if (prior.current.owner !== owner) prior.current = { owner, personal: new Set() };
    if (!agentId) return;
    const detail = access.status === 'ready' ? access.value.detail : undefined;
    if (detail && detail.id !== agentId) return;
    if (confirmedDeleted) {
      prior.current.personal.delete(agentId);
      return;
    }
    if (detail && detail.access !== 'shared') prior.current.personal.add(agentId);
    const lost = (access.status === 'error' && !access.transient) || detail?.access === 'shared';
    if (!lost) return;
    if (!prior.current.personal.has(agentId)) {
      try {
        // A persisted personal draft retains the prior scope across reloads.
        if (!hasLegacyAgentDraft(owner, agentId)) return;
      } catch {
        return;
      }
    }
    prior.current.personal.clear();
    try {
      clearOwnerDrafts(owner);
    } catch {
      retainAgentDraftOwner();
    }
  }, [owner, agentId, detail, access, confirmedDeleted]);
}
