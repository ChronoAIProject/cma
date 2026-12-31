import { useCallback, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AgentDetail } from '../api/types';
import type { DeleteAction } from '../deletion';
import { useAgentAccess } from './agentAccess';
import { useOwnerViews } from './retainedOwnerViews';
import { useOpeningPreparation } from '../agent/useOpeningPreparation';
import { useIdentityUncertain } from '../auth/context';
import { clearDeletedAgentDraft } from '../agent/draftStorage';
import { parseRoute, type AppRouter } from '../routing/routes';
import { useQuerySession } from '../data/queryIdentity';
import { useTaskExperience } from '../data/taskExperience';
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
  initialDocumentRoute = false,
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
  const identityUncertain = useIdentityUncertain();
  const hasCurrentIdentity = visible && !identityUncertain;
  const accessStatus =
    agentAccess.state.status === 'error' && !agentAccess.state.transient
      ? agentAccess.state.httpStatus
      : undefined;
  const taskUnavailable = hasCurrentIdentity && (accessStatus === 403 || accessStatus === 404);
  const fileSaves = useFileSaveOwner();
  const clearAgentSaves = fileSaves?.clearAgent;
  const withdrawAgentSaves = fileSaves?.withdraw;
  const accessRefused = agentAccess.state.status === 'error' && !agentAccess.state.transient;
  const accessShared =
    agentAccess.state.status === 'ready' && agentAccess.state.value.detail.access === 'shared';
  useLayoutEffect(() => {
    if (identityUncertain || agentId === undefined) return;
    if (accessRefused) clearAgentSaves?.(agentId);
    else if (accessShared && client.files)
      withdrawAgentSaves?.({ client: client.files, agentId, viewerId, shared: false }, 'withdrawn');
  }, [
    accessRefused,
    accessShared,
    agentId,
    clearAgentSaves,
    client.files,
    identityUncertain,
    viewerId,
    withdrawAgentSaves,
  ]);

  useEffect(() => {
    if (
      import.meta.env.VITE_DENIED_AGENT_HOME_ENABLED !== 'true' ||
      !hasCurrentIdentity ||
      accessStatus !== 410
    )
      return;
    // The retained Agent view can receive a refusal while another service is active.
    const current = parseRoute(window.location.pathname);
    if (current.kind === 'agent' && current.agentId === agentId)
      navigate({ kind: 'agent_manager' }, { replace: true });
  }, [agentId, accessStatus, hasCurrentIdentity, navigate]);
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
  const authorized = personalAgentId !== undefined && !accessUncertain;
  const overlapOpeningReads =
    initialDocumentRoute &&
    authorized &&
    detail !== undefined &&
    !retired &&
    session.ready &&
    session.subject === viewerId;
  // Start the scoped policy query before the surface mounts to observe it.
  useTaskExperience(client, overlapOpeningReads ? viewerId : undefined);
  useOpeningPreparation(
    client,
    agentId,
    viewerId,
    authorized,
    !visible ||
      opening.retained ||
      shared !== undefined ||
      agentAccess.state.status === 'error' ||
      (client.resourceViews !== undefined && detail === undefined) ||
      retired,
    agentAccess.personalLineage,
    authEpoch,
    overlapOpeningReads,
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
  const fileDownload = {
    notice: showDownloadNotice ? notice : undefined,
    sidePanel: { beginFileDownload: beginDownload, onAccessChanged: onFileAccessChanged },
  };
  const canKeepPersonalView = personalAgentId !== undefined && !identityUncertain;
  return {
    viewerId,
    agentAccess,
    taskUnavailable,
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
    retired,
  };
}

export function leaveDeletedAgent(
  owner: string,
  agentId: string | undefined,
  navigate: AppRouter['navigate'],
) {
  if (agentId) clearDeletedAgentDraft(owner, agentId);
  navigate({ kind: 'home' });
}

export function leaveAfterSidebarDelete(
  action: DeleteAction,
  access: ReturnType<typeof useConsoleAgentAccess>,
  detail: AgentDetail | undefined,
  navigate: AppRouter['navigate'],
  dismissSidebar: () => void,
) {
  const agentId = access.selectedAgent;
  if (!agentId || access.accessUncertain) return false;
  const parents = detail ?? access.agentAccess.personalLineage;
  const lineage =
    parents && ('id' in parents ? parents.id : parents.agentId) === agentId ? parents : undefined;
  const matches =
    action.kind === 'delete_agent'
      ? action.agentId === agentId
      : lineage &&
        (action.kind === 'remove_workspace'
          ? action.workspaceId === ('id' in lineage ? lineage.workspace.id : lineage.workspaceId)
          : action.sandboxId === ('id' in lineage ? lineage.sandbox.id : lineage.sandboxId));
  if (!matches) return false;
  clearDeletedAgentDraft(access.viewerId, agentId);
  dismissSidebar();
  navigate({ kind: 'home' }, { replace: true });
  return true;
}
