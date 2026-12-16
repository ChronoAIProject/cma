import { useCallback, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { useFileSaveOwner } from '../data/agentFiles/save';
import type { CmaWebClient } from '../api/client';
import { useAgentAccess } from './agentAccess';
import { useOwnerViews } from './retainedOwnerViews';
import { useOpeningPreparation } from '../agent/useOpeningPreparation';
import { useIdentityUncertain } from '../auth/context';
import { clearOwnerDrafts } from '../agent/draftStorage';
import { observedAccess } from '../auth/accessPolicy';
import { parseRoute, type AppRouter } from '../routing/routes';
import { useQuerySession } from '../data/queryIdentity';
import { usePageFocused } from '../data/pageFocus';
import { useFileSaveOwner } from '../data/agentFiles/save';
import { useFileDownloadNotice } from './useFileDownloadNotice';

/** Keep personal routing and retained origin data inside the same access boundary. */
export function useConsoleAgentAccess(
  client: CmaWebClient,
  agentId: string | undefined,
  viewerId: string,
  authEpoch: number,
  navigate: AppRouter['navigate'],
  visible: boolean,
  authorityObservation?: Parameters<typeof useAgentAccess>[4],
) {
  const ownerViews = useOwnerViews();
  const authority = useMemo(() => ({ client, authEpoch }), [client, authEpoch]);
  const agentAccess = useAgentAccess(
    client.resourceViews,
    agentId,
    viewerId,
    authority,
    authorityObservation,
    visible,
  );
  const gate = observedAccess(agentAccess.state);
  const denied = gate.state === 'forbidden' || gate.reason === 'missing';
  const identityUncertain = useIdentityUncertain();
  const mayRedirect = visible && !identityUncertain;
  const clearAgentSaves = useFileSaveOwner()?.clearAgent;
  useEffect(() => {
    if (
      agentId !== undefined &&
      agentAccess.state.status === 'error' &&
      !agentAccess.state.transient
    )
      clearAgentSaves?.(agentId);
  }, [agentAccess.state, agentId, clearAgentSaves]);

  useEffect(() => {
    if (import.meta.env.VITE_DENIED_AGENT_HOME_ENABLED !== 'true' || !mayRedirect || !denied)
      return;
    // The retained Agent view can receive a refusal while another service is active.
    const current = parseRoute(window.location.pathname);
    if (current.kind === 'agent' && current.agentId === agentId)
      navigate({ kind: 'agent_manager' }, { replace: true });
  }, [agentId, denied, mayRedirect, navigate]);
  const downloadScope = useMemo(
    () => ({ authority, agentId, viewerId }),
    [authority, agentId, viewerId],
  );
  const session = useQuerySession();
  const pageFocused = usePageFocused();
  const accessLost =
    (agentAccess.state.status === 'error' && !agentAccess.state.transient) ||
    (agentAccess.state.status === 'ready' &&
      (agentAccess.state.value.detail.access !== 'shared' ||
        agentAccess.state.value.access?.capabilities.includes('view_files') !== true));
  const { notice, beginDownload, clear } = useFileDownloadNotice(downloadScope, accessLost);
  const reload = agentAccess.reload;
  const onFileAccessChanged = useCallback(() => {
    clear();
    reload();
  }, [clear, reload]);
  // A returning personal view already owns a transport. Its reopen path checks
  // identity itself; preparing another selection would add competing reads.
  const [opening, setOpening] = useState({
    scope: downloadScope,
    retained: agentAccess.personalReady,
  });
  if (opening.scope !== downloadScope)
    setOpening({ scope: downloadScope, retained: agentAccess.personalReady });
  useEffect(() => {
    if (
      agentId !== undefined &&
      ((agentAccess.state.status === 'error' && !agentAccess.state.transient) ||
        (agentAccess.state.status === 'ready' &&
          agentAccess.state.value.detail.access === 'shared'))
    )
      ownerViews?.origins.delete(agentId);
  }, [agentId, agentAccess.state, ownerViews]);
  const shared =
    agentAccess.state.status === 'ready' && agentAccess.state.value.detail.access === 'shared'
      ? agentAccess.state.value.detail
      : undefined;
  const [previousSharedScope, setPreviousSharedScope] = useState<typeof downloadScope>();
  const checking =
    agentAccess.state.status === 'loading' ||
    (agentAccess.state.status === 'error' && agentAccess.state.transient === true);
  const sharedPanel = shared !== undefined || (checking && previousSharedScope === downloadScope);
  const sharedScope = sharedPanel ? downloadScope : undefined;
  if (sharedScope !== previousSharedScope) setPreviousSharedScope(sharedScope);
  const accessUncertain =
    !visible || identityUncertain || agentAccess.personalReadOnly || (!shared && sharedPanel);
  const personalAgentId =
    client.resourceViews === undefined || agentAccess.personalReady ? agentId : undefined;
  const detail = agentAccess.state.status === 'ready' ? agentAccess.state.value.detail : undefined;
  const retired = detail?.access !== 'shared' && detail?.sandbox.status === 'retired';
  useOpeningPreparation(
    client,
    agentId,
    viewerId,
    personalAgentId !== undefined && !accessUncertain,
    !visible ||
      opening.retained ||
      shared !== undefined ||
      agentAccess.state.status === 'error' ||
      (client.resourceViews !== undefined && detail === undefined) ||
      retired,
    agentAccess.personalLineage,
    authEpoch,
  );
  const showDownloadNotice =
    visible &&
    pageFocused &&
    session.ready &&
    session.signal !== undefined &&
    !session.signal.aborted &&
    session.subject === viewerId &&
    session.epoch === authEpoch &&
    (shared !== undefined || (agentAccess.state.status === 'error' && agentAccess.state.transient));
  const withdrawSave = useFileSaveOwner()?.withdraw;
  const personalSaveAccessWithdrawn =
    !identityUncertain &&
    ((agentAccess.state.status === 'error' && !agentAccess.state.transient) || shared !== undefined);
  useLayoutEffect(() => {
    if (personalSaveAccessWithdrawn && agentId && client.files)
      withdrawSave?.({ client: client.files, agentId, viewerId, shared: false }, 'withdrawn');
  }, [agentId, client.files, personalSaveAccessWithdrawn, viewerId, withdrawSave]);
  const fileDownload = {
    notice: showDownloadNotice ? notice : undefined,
    sidePanel: { beginFileDownload: beginDownload, onAccessChanged: onFileAccessChanged },
  };
  const canKeepPersonalView = personalAgentId !== undefined && !identityUncertain;
  return {
    agentAccess,
    accessUncertain,
    canKeepPersonalView,
    recheckingPersonalView:
      visible &&
      canKeepPersonalView &&
      agentAccess.personalReadOnly &&
      agentAccess.state.status === 'loading',
    shared,
    sharedPanel,
    personalAgentId,
    fileDownload,
    selectedAgent: agentId,
  };
}

export function leaveDeletedAgent(owner: string, navigate: AppRouter['navigate']) {
  try {
    clearOwnerDrafts(owner);
  } finally {
    navigate({ kind: 'home' });
  }
}
