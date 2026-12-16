import { useFundingDispatchGuard } from './data/useFundingDispatchGuard';
import { fundingActionMessage, type FundingActionMessage } from './data/fundingActionMessage';
import {
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from 'react';
import { SandboxFundingError } from '@cma/client';
import { useSandboxFunding } from './data/sandboxStanding';
import type { ResourceChange } from './agent/resourceChange';
import { Presence } from './ui/Presence';
import type { CmaWebClient } from './api/client';
import { CommandKeys } from './api/client';
import { invalidateSandboxRead } from './api/detailReads';
import type { TreeAction } from './shell/Tree';
import type { NavigationState } from './shell/navigation';
import { StopAgentDialog } from './agent/StopAgentDialog';
import { DeletionDialog } from './DeletionDialog';
import { useConnectionGate } from './connections/useConnectionGate';
import {
  restoreDeletion,
  type DeleteAction,
  type DeletionRequest,
  type AgentDeletionPermissions,
} from './deletion';
import { persistDeletion, restoreDeletions, sameDeletionRequest } from './deletionRecovery';
import {
  reconcileDeletionRequests,
  type DeletionSettlements,
} from './useDeletionNoticeReconciliation';
import { DeletionProgress, deletionReturnFocus } from './DeletionProgress';
import {
  useDeletionNotice,
  useDeletionToast,
  type DeletionNoticeContext,
} from './useDeletionNotice';
import { useHistoryExport } from './agent/useHistoryExport';
import type { AppRoute } from './routing/routes';
import { SandboxActionObservations } from './sandbox/SandboxActionObservations';
import {
  publishSandboxActionToast,
  sandboxActionResource,
  type SandboxActionRequest,
} from './sandbox/sandboxActionRequest';
import { invalidateToasts, publishToast, setToastScope } from './state/toasts';
import { useAcceptedDeletionChecks } from './data/acceptedDeletionChecks';
import { useIdentityUncertain } from './auth/context';

export type CreateAction =
  | Extract<TreeAction, { kind: 'new_agent' | 'new_workspace' }>
  | { kind: 'new_agent' }
  | { kind: 'new_sandbox' };
type LifecycleAction = Exclude<
  TreeAction,
  { kind: 'new_agent' | 'new_workspace' | 'export_history' | 'export_retained_conversation' }
>;

export function useResourceActions(
  client: CmaWebClient,
  onChanged: (target: ResourceChange) => void,
  onCreate?: (action: CreateAction) => void,
  viewerId = 'current',
  onNavigate?: (route: AppRoute) => void,
  enabled = true,
  agentPermissions?: AgentDeletionPermissions,
  settlements?: DeletionSettlements,
  noticeContext: DeletionNoticeContext = { view: '', environment: true },
  recheckEpoch?: number,
  navigation?: NavigationState,
) {
  const funding = useSandboxFunding();
  const canSpend = useFundingDispatchGuard();
  const changed = useRef(onChanged);
  useLayoutEffect(() => {
    changed.current = onChanged;
  }, [onChanged]);
  const [deletion, setDeletion] = useState<
    | {
        request: DeletionRequest;
        restored: boolean;
        getReturnFocus?: () => HTMLElement | null;
      }
    | undefined
  >(() => {
    const request = restoreDeletion(viewerId);
    return request === undefined || request.accepted ? undefined : { request, restored: true };
  });
  const [deletionRequests, setDeletionRequests] = useState(() => restoreDeletions(viewerId));
  const identityUncertain = useIdentityUncertain();
  const verifiedEpoch = identityUncertain ? undefined : recheckEpoch;
  const authEpoch = recheckEpoch ?? 0;
  const authorized = enabled && !identityUncertain;
  const authority = useMemo(
    () => ({ client, viewerId, authEpoch, authorized }),
    [client, viewerId, authEpoch, authorized],
  );
  const currentAuthority = useRef<typeof authority>(undefined);
  useLayoutEffect(() => {
    currentAuthority.current = authority;
    return () => {
      currentAuthority.current = undefined;
      invalidateToasts({ viewerId, authEpoch, resourcePrefix: 'agent-manager:' });
    };
  }, [authority, viewerId, authEpoch]);
  const updateDeletionCheck = useCallback((request: DeletionRequest) => {
    setDeletionRequests((current) =>
      current.map((item) => (sameDeletionRequest(item, request) ? request : item)),
    );
  }, []);
  useAcceptedDeletionChecks(client, viewerId, verifiedEpoch, deletionRequests, updateDeletionCheck);
  const notice = useDeletionNotice(viewerId, deletionRequests, noticeContext);
  const queueReturnFocus = useRef<(() => HTMLElement | null) | undefined>(undefined);
  const openDeletionList = (event?: MouseEvent<HTMLButtonElement>) => {
    if (noticeDisabled) return;
    queueReturnFocus.current = deletionReturnFocus(event?.currentTarget ?? document.activeElement);
    notice.openList();
  };
  const settled =
    settlements?.client === client && settlements.viewerId === viewerId ? settlements.requests : [];
  const [stoppedDeletions, setStoppedDeletions] = useState<readonly DeletionRequest[]>([]);
  const [deletionScope, setDeletionScope] = useState({ client, viewerId, enabled, settlements });
  const sameAuthority =
    deletionScope.client === client &&
    deletionScope.viewerId === viewerId &&
    deletionScope.enabled === enabled;
  if (!sameAuthority || deletionScope.settlements !== settlements) {
    setDeletionScope({ client, viewerId, enabled, settlements });
    if (!sameAuthority) setStoppedDeletions([]);
    setDeletionRequests((current) =>
      reconcileDeletionRequests(
        deletionScope.viewerId === viewerId ? current : [],
        restoreDeletions(viewerId),
        settled,
      ),
    );
  }
  const isStopped = (request: DeletionRequest) =>
    stoppedDeletions.some((item) => sameDeletionRequest(item, request));
  const refreshDeletions = () => {
    setDeletionRequests((current) =>
      reconcileDeletionRequests(current, restoreDeletions(viewerId), settled),
    );
  };
  const reopenDeletion = (request: DeletionRequest, getReturnFocus = deletionReturnFocus()) =>
    setDeletion({
      request: restoreDeletions(viewerId).find((item) => item.key === request.key) ?? request,
      restored: true,
      getReturnFocus,
    });
  const [stopping, setStopping] = useState<{ agentId: string; key: string }>();
  const [sandboxRequests, setSandboxRequests] = useState<readonly SandboxActionRequest[]>([]);
  const setSandboxRequest = (request: SandboxActionRequest) =>
    setSandboxRequests((current) => [
      ...current.filter((item) => item.action.sandboxId !== request.action.sandboxId),
      request,
    ]);
  const currentSandboxRequests = sandboxRequests.filter(
    (request) => request.scope.viewerId === viewerId && request.scope.authEpoch === authEpoch,
  );
  const deletingSandboxIds = new Set(
    deletionRequests.flatMap((request) =>
      request.accepted && request.action.kind === 'delete_sandbox'
        ? [request.action.sandboxId]
        : [],
    ),
  );
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | FundingActionMessage>();
  const keys = useRef(new CommandKeys());
  const inFlight = useRef(false);
  const connectionScope = useMemo(() => ({ client, viewerId }), [client, viewerId]);
  const connections = useConnectionGate(enabled, connectionScope);
  const history = useHistoryExport(client, viewerId, authorized, authority);
  const execute = async (action: LifecycleAction) => {
    if (currentAuthority.current !== authority || !authorized || inFlight.current) return;
    if (action.kind === 'revive_sandbox' && !canSpend()) return;
    inFlight.current = true;
    setPending(true);
    setError(undefined);
    connections.clearError();
    const scope = JSON.stringify(action);
    const options = { idempotencyKey: keys.current.for(scope) };
    const sandboxAction =
      action.kind === 'pause_sandbox' || action.kind === 'revive_sandbox' ? action : undefined;
    const toastScope = sandboxAction
      ? {
          viewerId,
          authEpoch,
          resource: sandboxActionResource(sandboxAction.sandboxId),
          stateRevision: `${sandboxAction.kind === 'pause_sandbox' ? 'paused' : 'active'}:${options.idempotencyKey}`,
        }
      : undefined;
    if (sandboxAction && toastScope) {
      setToastScope(toastScope);
      setSandboxRequest({
        action: sandboxAction,
        key: options.idempotencyKey,
        phase: 'submitting',
        scope: toastScope,
      });
    }
    try {
      let acceptedRevision: number | undefined;
      switch (action.kind) {
        case 'pause_sandbox':
          acceptedRevision = await client.pauseSandbox(action.sandboxId, options);
          break;
        case 'revive_sandbox':
          acceptedRevision = await client.reviveSandbox(action.sandboxId, options);
          break;
        case 'delete_sandbox':
          await client.deleteSandbox(action.sandboxId, options);
          break;
        case 'remove_workspace':
          await client.removeWorkspace(action.workspaceId, options);
          break;
        case 'stop_agent':
          await client.stopAgent(action.agentId, options);
          break;
        case 'delete_agent':
          await client.deleteAgent(action.agentId, options);
          break;
      }
      keys.current.settle(scope);
      if (currentAuthority.current !== authority) return;
      if (sandboxAction && toastScope) {
        invalidateSandboxRead(client, sandboxAction.sandboxId);
        setSandboxRequest({
          action: sandboxAction,
          key: options.idempotencyKey,
          phase: 'accepted',
          acceptedRevision,
          scope: toastScope,
        });
        publishSandboxActionToast(sandboxAction, toastScope, { kind: 'accepted' });
      }
      changed.current(action);
    } catch (failure: unknown) {
      if (currentAuthority.current !== authority) return;
      if (failure instanceof SandboxFundingError && sandboxAction?.kind === 'revive_sandbox') {
        funding?.reportRefusal(failure);
        const recovering = sandboxRequests.some(
          ({ key, phase }) => key === options.idempotencyKey && phase === 'uncertain',
        );
        if (!recovering) {
          keys.current.settle(scope);
          setSandboxRequests((requests) =>
            requests.filter(({ key }) => key !== options.idempotencyKey),
          );
          setError({
            kind: 'sandbox-funding-refusal',
            status: failure.status,
            action: 'resume',
            scope: funding?.scope,
          });
          return;
        }
      }
      if (sandboxAction && toastScope) {
        setSandboxRequest({
          action: sandboxAction,
          key: options.idempotencyKey,
          phase: 'uncertain',
          scope: toastScope,
        });
        publishSandboxActionToast(sandboxAction, toastScope, { kind: 'uncertain', onNavigate });
      } else {
        setError('The operation did not complete. Try again.');
      }
      console.debug(
        'Resource command could not be confirmed',
        failure instanceof Error ? failure.name : 'Unknown failure',
      );
    } finally {
      inFlight.current = false;
      setPending(false);
    }
  };
  const viewDeletion = (sandboxId: string) => {
    if (!authorized || pending || stopping || deletion) return;
    const retained = deletionRequests.find(
      (request) =>
        request.action.kind === 'delete_sandbox' && request.action.sandboxId === sandboxId,
    );
    const request =
      retained ??
      persistDeletion(viewerId, {
        action: { kind: 'delete_sandbox', sandboxId },
        key: keys.current.for(JSON.stringify({ kind: 'delete_sandbox', sandboxId })),
        accepted: true,
      });
    if (!retained) setDeletionRequests((current) => [...current, request]);
    reopenDeletion(request);
  };
  const select = (action: TreeAction, eligibility?: AbortSignal) => {
    if (!authorized) return;
    if (action.kind === 'new_agent' || action.kind === 'new_workspace') {
      onCreate?.(action);
    } else if (action.kind === 'stop_agent') {
      if (pending || stopping || deletion) return;
      setStopping({ agentId: action.agentId, key: keys.current.for(JSON.stringify(action)) });
    } else if (action.kind === 'export_history' || action.kind === 'export_retained_conversation') {
      if (pending || stopping || deletion || connections.pending) return;
      void history.run(action.agentId, action.kind === 'export_retained_conversation');
    } else if (['delete_sandbox', 'remove_workspace', 'delete_agent'].includes(action.kind)) {
      if (pending || deletion !== undefined) return;
      if (action.kind === 'delete_sandbox') {
        invalidateToasts({
          viewerId,
          authEpoch,
          resource: sandboxActionResource(action.sandboxId),
        });
      }
      setError(undefined);
      const same = deletionRequests.find(
        (request) => JSON.stringify(request.action) === JSON.stringify(action),
      );
      if (same) {
        reopenDeletion(same);
        return;
      }
      setDeletion(
        retained === undefined || retained.accepted || retained.stop?.phase === 'blocked'
          ? {
              request: {
                action: action as DeleteAction,
                key: keys.current.for(JSON.stringify(action)),
                accepted: false,
              },
              restored: false,
            }
          : { request: retained, restored: true },
      );
    } else if (action.kind === 'revive_sandbox') {
      if (eligibility?.aborted) return;
      setError(undefined);
      const target = { type: 'sandbox' as const, id: action.sandboxId };
      const cancel = () => connections.cancelFor(target);
      const release = () => eligibility?.removeEventListener('abort', cancel);
      eligibility?.addEventListener('abort', cancel, { once: true });
      void connections.checkAndRun(
        target,
        viewerId,
        () => {
          release();
          if (!eligibility?.aborted) void execute(action);
        },
        undefined,
        release,
      );
      return cancel;
    } else {
      void execute(action);
    }
  };
  const retained = deletionRequests.find((request) => !request.accepted) ?? deletionRequests.at(-1);
  const noticeDisabled = !authorized || pending || deletion !== undefined || stopping !== undefined;
  const agentDeletion =
    enabled && noticeContext.agentId
      ? deletionRequests.find(
          (request) =>
            request.accepted &&
            request.action.kind === 'delete_agent' &&
            request.action.agentId === noticeContext.agentId,
        )
      : undefined;
  useDeletionToast({
    viewerId,
    authEpoch,
    authorized,
    requests: deletionRequests,
    isStopped,
    eligible: notice.eligible,
    disabled: noticeDisabled,
    onOpen: openDeletionList,
    onDismiss: notice.dismiss,
  });
  useLayoutEffect(() => {
    const resource = 'agent-manager:history-export';
    if (!authorized || !history.completionId) return;
    const scope = { viewerId, authEpoch, resource, stateRevision: history.completionId };
    setToastScope(scope);
    publishToast({ id: resource, scope, tone: 'success', message: 'History exported.' });
  }, [authorized, viewerId, authEpoch, history.completionId]);
  return {
    select,
    viewDeletion,
    environmentNotice: undefined as ReactNode,
    deletingSandboxIds,
    unknownDeletingSandboxIds: new Set(
      deletionRequests.flatMap((request) =>
        !request.accepted && request.action.kind === 'delete_sandbox'
          ? [request.action.sandboxId]
          : [],
      ),
    ),
    busySandboxIds: new Set(
      currentSandboxRequests
        .filter((request) => request.phase === 'accepted' || request.phase === 'submitting')
        .map((request) => request.action.sandboxId),
    ),
    pending:
      pending ||
      history.pending ||
      deletion !== undefined ||
      stopping !== undefined ||
      connections.pending,
    error:
      history.error ??
      fundingActionMessage(error, funding?.enabled ? funding.scope : undefined) ??
      connections.error,
    deletionReceipts: authorized ? deletionRequests : [],
    isDeletionStopped: isStopped,
    viewDeletionReceipt: (request: DeletionRequest) => {
      if (!noticeDisabled) reopenDeletion(request);
    },
    viewDeletionStatus: noticeDisabled
      ? undefined
      : agentDeletion
        ? () => reopenDeletion(agentDeletion)
        : retained === undefined
          ? undefined
          : openDeletionList,
    deletionStatusButton: undefined as ReactNode,
    notice: (
      <>
        {notice.open && !noticeDisabled && deletionRequests.length > 0 ? (
          <DeletionProgress
            requests={deletionRequests}
            navigation={navigation}
            isStopped={isStopped}
            getReturnFocus={() => queueReturnFocus.current?.() ?? null}
            onClose={notice.closeList}
            onViewStatus={(request) => {
              notice.closeList();
              reopenDeletion(request, queueReturnFocus.current);
            }}
          />
        ) : null}
        <SandboxActionObservations
          client={client}
          requests={currentSandboxRequests}
          enabled={authorized}
          onSettled={(request, complete) => {
            setSandboxRequests((current) => current.filter((item) => item.key !== request.key));
            if (currentAuthority.current === authority && (complete || authorized))
              changed.current(request.action);
          }}
          onNavigate={onNavigate}
        />
      </>
    ),
    overlay: (
      <>
        {connections.dialog}
        {stopping ? (
          <StopAgentDialog
            client={client}
            agentId={stopping.agentId}
            requestKey={stopping.key}
            onChanged={() => changed.current({ kind: 'stop_agent', agentId: stopping.agentId })}
            onStopped={() =>
              keys.current.settle(JSON.stringify({ kind: 'stop_agent', agentId: stopping.agentId }))
            }
            onClose={() => setStopping(undefined)}
          />
        ) : null}
        <Presence>
          {deletion === undefined ? null : (
            <DeletionDialog
              key={deletion.request.key}
              client={client}
              viewerId={viewerId}
              agentPermissions={agentPermissions}
              enabled={enabled}
              settlements={settlements}
              initial={deletion.request}
              restored={deletion.restored}
              backgroundOnAcceptance
              onChanged={() => {
                refreshDeletions();
                changed.current(deletion.request.action);
              }}
              onRequestChanged={(request, stopped) => {
                if (request && stopped !== undefined) {
                  setStoppedDeletions((current) => {
                    const rest = current.filter((item) => !sameDeletionRequest(item, request));
                    if (stopped === rest.length < current.length) return current;
                    return stopped ? [...rest, request] : rest;
                  });
                  return;
                }
                setDeletionRequests((current) => [
                  ...current.filter((item) => item.key !== deletion.request.key),
                  ...(request ? [request] : []),
                ]);
              }}
              onAccepted={() => setDeletion(undefined)}
              onAbandoned={(request) => keys.current.settle(JSON.stringify(request.action))}
              getReturnFocus={deletion.getReturnFocus}
              onClose={() => {
                setDeletion(undefined);
                refreshDeletions();
              }}
            />
          )}
        </Presence>
      </>
    ),
  };
}
