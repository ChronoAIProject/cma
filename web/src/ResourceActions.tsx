import { useFundingDispatchGuard } from './data/useFundingDispatchGuard';
import { fundingActionMessage, type FundingActionMessage } from './data/fundingActionMessage';
import { useLayoutEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode } from 'react';
import { creditStopRecoveryPage, isCreditStopRefusal, SandboxFundingError } from '@cma/client';
import { CreditTopUpAction } from './usage/CreditTopUpAction';
import { limitMessage } from './vocabulary/limits';
import { useSandboxFunding } from './data/sandboxStanding';
import type { ResourceChange } from './agent/resourceChange';
import { Presence } from './ui/Presence';
import type { CmaWebClient } from './api/client';
import { CommandKeys } from './api/client';
import { invalidateSandboxRead } from './api/detailReads';
import type { TreeAction, TreePermissions } from './shell/Tree';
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
import { restoreDeletions } from './deletionRecovery';
import type { DeletionSettlements } from './useDeletionNoticeReconciliation';
import { useDeletionReceipts } from './useDeletionReceipts';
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
import { useQuerySession } from './data/queryIdentity';

export type CreateAction =
  | Extract<TreeAction, { kind: 'new_agent' | 'new_workspace' }>
  | { kind: 'new_agent' }
  | { kind: 'new_sandbox' };
export function useResourceActions(
  client: CmaWebClient,
  onChanged: (target: ResourceChange) => void,
  onCreate?: (action: CreateAction) => void,
  viewerId = 'current',
  onNavigate?: (route: AppRoute) => void,
  enabled = true,
  agentPermissions?: AgentDeletionPermissions &
    Partial<Pick<TreePermissions, 'deleteSandbox' | 'removeWorkspace'>>,
  settlements?: DeletionSettlements,
  noticeContext: DeletionNoticeContext = { view: '', environment: true },
  recheckEpoch?: number,
  navigation?: NavigationState,
  onSidebarDeletionAccepted?: (
    action: DeleteAction,
    dismiss: () => void,
  ) => HTMLElement | null | undefined,
) {
  const funding = useSandboxFunding();
  const canSpend = useFundingDispatchGuard();
  const focusAfterDeletion = useRef<{ key: string; element: HTMLElement }>(undefined);
  const callbacks = useRef({ onChanged, onSidebarDeletionAccepted });
  useLayoutEffect(() => {
    callbacks.current = { onChanged, onSidebarDeletionAccepted };
  }, [onChanged, onSidebarDeletionAccepted]);
  const [deletion, setDeletion] = useState<
    | {
        request: DeletionRequest;
        restored: boolean;
        owner: string;
        getReturnFocus?: () => HTMLElement | null;
        dismissSidebar?: () => void;
      }
    | undefined
  >(() => {
    const request = restoreDeletion(viewerId);
    return request === undefined || request.accepted
      ? undefined
      : { request, restored: true, owner: viewerId };
  });
  const { ready: sessionReady, signal: sessionSignal } = useQuerySession();
  const verifiedEpoch = sessionReady ? recheckEpoch : undefined;
  const authEpoch = recheckEpoch ?? 0;
  const authorized = enabled && sessionReady;
  const deleteAllowed = (action: DeleteAction) =>
    (action.kind === 'delete_sandbox'
      ? agentPermissions?.deleteSandbox
      : action.kind === 'remove_workspace'
        ? agentPermissions?.removeWorkspace
        : agentPermissions?.deleteAgent) !== false;
  if (
    deletion &&
    (deletion.owner !== viewerId ||
      (sessionSignal &&
        authorized &&
        !deletion.request.accepted &&
        !deleteAllowed(deletion.request.action)))
  )
    setDeletion(undefined);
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
  const { deletionRequests, isStopped, refreshDeletions, changeReceipt, findReceipt } =
    useDeletionReceipts(client, viewerId, authorized, settlements);
  useAcceptedDeletionChecks(client, viewerId, verifiedEpoch, deletionRequests);
  const notice = useDeletionNotice(viewerId, deletionRequests, noticeContext);
  const queueReturnFocus = useRef<(() => HTMLElement | null) | undefined>(undefined);
  const openDeletionList = (event?: MouseEvent<HTMLButtonElement>) => {
    if (noticeDisabled) return;
    queueReturnFocus.current = deletionReturnFocus(event?.currentTarget ?? document.activeElement);
    notice.openList();
  };
  const reopenDeletion = (request: DeletionRequest, getReturnFocus = deletionReturnFocus()) =>
    setDeletion({
      request: restoreDeletions(viewerId).find((item) => item.key === request.key) ?? request,
      restored: true,
      owner: viewerId,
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
  const [creditRecovery, setCreditRecovery] = useState<{
    authority: typeof authority;
    page: string | undefined;
  }>();
  const keys = useRef(new CommandKeys());
  const inFlight = useRef(false);
  const connectionScope = useMemo(() => ({ client, viewerId }), [client, viewerId]);
  const connections = useConnectionGate(enabled, connectionScope);
  const history = useHistoryExport(client, viewerId, authorized, authority);
  const execute = async (
    action: Extract<TreeAction, { kind: 'pause_sandbox' | 'revive_sandbox' }>,
  ) => {
    if (currentAuthority.current !== authority || !authorized || inFlight.current) return;
    if (action.kind === 'revive_sandbox' && !canSpend()) return;
    inFlight.current = true;
    setPending(true);
    setError(undefined);
    setCreditRecovery(undefined);
    connections.clearError();
    const scope = JSON.stringify(action);
    const options = { idempotencyKey: keys.current.for(scope) };
    const toastScope = {
      viewerId,
      authEpoch,
      resource: sandboxActionResource(action.sandboxId),
      stateRevision: `${action.kind === 'pause_sandbox' ? 'paused' : 'active'}:${options.idempotencyKey}`,
    };
    setToastScope(toastScope);
    setSandboxRequest({
      action,
      key: options.idempotencyKey,
      phase: 'submitting',
      scope: toastScope,
    });
    try {
      const acceptedRevision =
        action.kind === 'pause_sandbox'
          ? await client.pauseSandbox(action.sandboxId, options)
          : await client.reviveSandbox(action.sandboxId, options);
      keys.current.settle(scope);
      if (currentAuthority.current !== authority) return;
      invalidateSandboxRead(client, action.sandboxId);
      setSandboxRequest({
        action,
        key: options.idempotencyKey,
        phase: 'accepted',
        acceptedRevision,
        scope: toastScope,
      });
      publishSandboxActionToast(action, toastScope, { kind: 'accepted' });
      callbacks.current.onChanged(action);
    } catch (failure: unknown) {
      if (currentAuthority.current !== authority) return;
      if (
        action.kind === 'revive_sandbox' &&
        (failure instanceof SandboxFundingError || isCreditStopRefusal(failure))
      ) {
        if (failure instanceof SandboxFundingError) funding?.reportRefusal(failure);
        const recovering = sandboxRequests.some(
          ({ key, phase }) => key === options.idempotencyKey && phase === 'uncertain',
        );
        if (!recovering) {
          keys.current.settle(scope);
          setSandboxRequests((requests) =>
            requests.filter(({ key }) => key !== options.idempotencyKey),
          );
          if (isCreditStopRefusal(failure)) {
            setError(limitMessage(failure) ?? failure.message);
            setCreditRecovery({ authority, page: creditStopRecoveryPage(failure) });
          } else {
            setError({
              kind: 'sandbox-funding-refusal',
              status: failure.status,
              action: 'resume',
              scope: funding?.scope,
            });
          }
          return;
        }
      }
      setSandboxRequest({
        action,
        key: options.idempotencyKey,
        phase: 'uncertain',
        scope: toastScope,
      });
      publishSandboxActionToast(action, toastScope, { kind: 'uncertain', onNavigate });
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
    setDeletion({
      request: retained
        ? retained
        : {
            action: { kind: 'delete_sandbox', sandboxId },
            key: keys.current.for(JSON.stringify({ kind: 'delete_sandbox', sandboxId })),
            accepted: true,
          },
      restored: true,
      owner: viewerId,
      getReturnFocus: deletionReturnFocus(),
    });
  };
  const select = (
    action: TreeAction,
    eligibility?: AbortSignal,
    getReturnFocus?: () => HTMLElement | null,
    dismissSidebar?: () => void,
  ) => {
    if (!authorized) return;
    if (action.kind === 'new_agent' || action.kind === 'new_workspace') {
      onCreate?.(action);
    } else if (action.kind === 'stop_agent') {
      if (pending || stopping || deletion) return;
      setStopping({ agentId: action.agentId, key: keys.current.for(JSON.stringify(action)) });
    } else if (action.kind === 'export_history' || action.kind === 'export_retained_conversation') {
      if (pending || stopping || deletion || connections.pending) return;
      void history.run(action.agentId, action.kind === 'export_retained_conversation');
    } else if (
      action.kind === 'delete_sandbox' ||
      action.kind === 'remove_workspace' ||
      action.kind === 'delete_agent'
    ) {
      if (pending || deletion !== undefined) return;
      if (action.kind === 'delete_sandbox') {
        invalidateToasts({
          viewerId,
          authEpoch,
          resource: sandboxActionResource(action.sandboxId),
        });
      }
      setError(undefined);
      const same = findReceipt(action);
      if (!same?.accepted && !deleteAllowed(action)) return;
      if (same) return reopenDeletion(same, getReturnFocus);
      setDeletion(
        retained === undefined || retained.accepted || retained.stop?.phase === 'blocked'
          ? {
              request: {
                action,
                key: keys.current.for(JSON.stringify(action)),
                accepted: false,
              },
              restored: false,
              owner: viewerId,
              getReturnFocus,
              dismissSidebar,
            }
          : { request: retained, restored: true, owner: viewerId, getReturnFocus },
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
    retiringSandboxIds: new Set(
      navigation?.status === 'ready' && !navigation.refreshError
        ? navigation.items.flatMap(({ sandbox }) =>
            sandbox.status === 'retiring' ? [sandbox.id] : [],
          )
        : [],
    ),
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
    selectFromSidebar: (action: TreeAction, dismiss: () => void) =>
      select(action, undefined, undefined, dismiss),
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
    viewAllDeletionReceipts: authorized && retained ? openDeletionList : undefined,
    viewDeletionStatus: noticeDisabled
      ? undefined
      : agentDeletion
        ? () => reopenDeletion(agentDeletion)
        : retained === undefined
          ? undefined
          : openDeletionList,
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
        {authorized && creditRecovery?.authority === authority ? (
          <CreditTopUpAction page={creditRecovery.page} />
        ) : null}
        <SandboxActionObservations
          client={client}
          requests={currentSandboxRequests}
          enabled={authorized}
          onSettled={(request, complete) => {
            setSandboxRequests((current) => current.filter((item) => item.key !== request.key));
            if (currentAuthority.current === authority && (complete || authorized))
              callbacks.current.onChanged(request.action);
          }}
          onNavigate={onNavigate}
        />
      </>
    ),
    overlay: (
      <>
        {authorized && connections.dialog}
        {authorized && stopping ? (
          <StopAgentDialog
            client={client}
            agentId={stopping.agentId}
            requestKey={stopping.key}
            onChanged={() =>
              callbacks.current.onChanged({ kind: 'stop_agent', agentId: stopping.agentId })
            }
            onStopped={() =>
              keys.current.settle(JSON.stringify({ kind: 'stop_agent', agentId: stopping.agentId }))
            }
            onClose={() => setStopping(undefined)}
          />
        ) : null}
        <Presence key={JSON.stringify([viewerId, authEpoch])}>
          {deletion === undefined ? null : (
            <DeletionDialog
              key={deletion.request.key}
              client={client}
              viewerId={viewerId}
              agentPermissions={agentPermissions}
              enabled={authorized}
              checkingSignIn={!sessionReady}
              settlements={settlements}
              initial={deletion.request}
              restored={deletion.restored}
              backgroundOnAcceptance
              onChanged={() => {
                refreshDeletions();
                callbacks.current.onChanged(deletion.request.action);
              }}
              onRequestChanged={(request, stopped) =>
                changeReceipt(deletion.request.key, request, stopped)
              }
              onAccepted={({ action }) => {
                setDeletion(undefined);
                const current = currentAuthority.current;
                if (
                  deletion.dismissSidebar &&
                  current?.authorized &&
                  current.viewerId === viewerId &&
                  current.authEpoch === authEpoch &&
                  current.client === client
                ) {
                  const element = callbacks.current.onSidebarDeletionAccepted?.(
                    action,
                    deletion.dismissSidebar,
                  );
                  if (element) focusAfterDeletion.current = { key: deletion.request.key, element };
                }
              }}
              onAbandoned={(request) => keys.current.settle(JSON.stringify(request.action))}
              getReturnFocus={
                deletion.dismissSidebar
                  ? () => {
                      const target = focusAfterDeletion.current;
                      if (target?.key === deletion.request.key) return target.element;
                      return deletion.getReturnFocus?.() ?? null;
                    }
                  : deletion.getReturnFocus
              }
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
