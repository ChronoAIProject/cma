import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { DeletionRequest } from './deletion';
import {
  readDismissedDeletionNotices,
  retainDismissedDeletionNotices,
} from './state/deletionNotice';
import { tabRecoveryGeneration } from './state/persisted';
import {
  invalidateToasts,
  publishToast,
  setToastScope,
  subscribeToastDismissal,
} from './state/toasts';

export interface DeletionNoticeContext {
  readonly view: string;
  readonly environment: boolean;
  readonly agentId?: string;
}

const resource = 'agent-manager:deletions';
const identity = (request: DeletionRequest) => {
  const action = request.action;
  return JSON.stringify([
    request.key,
    action.kind,
    action.kind === 'delete_sandbox'
      ? action.sandboxId
      : action.kind === 'delete_agent'
        ? action.agentId
        : action.workspaceId,
  ]);
};

export function useDeletionNotice(
  viewerId: string,
  requests: readonly DeletionRequest[],
  context: DeletionNoticeContext,
) {
  const generation = tabRecoveryGeneration();
  const [scope, setScope] = useState(() => ({
    generation,
    viewerId,
    view: context.view,
    dismissed: readDismissedDeletionNotices(viewerId),
    open: false,
  }));
  if (
    scope.generation !== generation ||
    scope.viewerId !== viewerId ||
    scope.view !== context.view
  ) {
    setScope({
      generation,
      viewerId,
      view: context.view,
      dismissed:
        scope.generation === generation && scope.viewerId === viewerId
          ? scope.dismissed
          : readDismissedDeletionNotices(viewerId),
      open: false,
    });
  } else if (scope.open && requests.length === 0) {
    setScope({ ...scope, open: false });
  }
  return {
    eligible: requests.some((request) => !scope.dismissed.includes(identity(request))),
    open: scope.open,
    openList: () => setScope((current) => ({ ...current, open: true })),
    closeList: () => setScope((current) => ({ ...current, open: false })),
    dismiss: () => {
      if (generation !== tabRecoveryGeneration()) return;
      const dismissed = [...new Set([...scope.dismissed, ...requests.map(identity)])];
      retainDismissedDeletionNotices(viewerId, dismissed);
      setScope((current) => ({ ...current, dismissed }));
    },
  };
}

export function useDeletionToast({
  viewerId,
  authEpoch,
  authorized,
  requests,
  retiringSandboxIds,
  isStopped,
  eligible,
  disabled,
  onOpen,
  onDismiss,
}: {
  readonly viewerId: string;
  readonly authEpoch: number;
  readonly authorized: boolean;
  readonly requests: readonly DeletionRequest[];
  readonly retiringSandboxIds: ReadonlySet<string>;
  readonly isStopped: (request: DeletionRequest) => boolean;
  readonly eligible: boolean;
  readonly disabled: boolean;
  readonly onOpen: () => void;
  readonly onDismiss: () => void;
}) {
  const notified = requests.filter(
    ({ accepted, retryAfterAt, uncertainWrite }) =>
      accepted || retryAfterAt === undefined || uncertainWrite === true,
  );
  const pending = notified.filter((request) => !isStopped(request));
  const unknown = pending.filter((request) => !request.accepted).length;
  const stopped = notified.length - pending.length;
  const deleting = pending.filter(
    ({ accepted, action }) =>
      accepted && (action.kind !== 'delete_sandbox' || retiringSandboxIds.has(action.sandboxId)),
  );
  const unverified = pending.length - unknown - deleting.length;
  const kind = deleting[0]?.action.kind;
  const name = deleting.every((request) => request.action.kind === kind)
    ? kind === 'delete_sandbox'
      ? 'environment'
      : kind === 'delete_agent'
        ? 'Agent'
        : 'Workspace'
    : 'resource';
  const count = deleting.length;
  const message = [
    unknown ? `We couldn’t confirm ${unknown} deletion request${unknown === 1 ? '' : 's'}` : '',
    unverified
      ? unverified === 1
        ? '1 environment deletion unverified'
        : `${unverified} environment deletions unverified`
      : '',
    count ? `Deleting ${count} ${name}${count === 1 ? '' : 's'}` : '',
    stopped
      ? stopped === 1
        ? '1 deletion needs attention'
        : `${stopped} deletions need attention`
      : '',
  ]
    .filter(Boolean)
    .join(' · ');
  const stateRevision = JSON.stringify(
    notified.map((request) => [
      identity(request),
      request.accepted,
      isStopped(request),
      deleting.includes(request),
    ]),
  );
  const scope = useMemo(
    () => ({ viewerId, authEpoch, resource, stateRevision }),
    [viewerId, authEpoch, stateRevision],
  );
  const callbacks = useRef({ onOpen, onDismiss });
  useLayoutEffect(() => {
    callbacks.current = { onOpen, onDismiss };
  });
  useLayoutEffect(
    () =>
      subscribeToastDismissal((entry) => {
        if (
          entry.id === resource &&
          entry.scope.viewerId === viewerId &&
          entry.scope.authEpoch === authEpoch
        )
          callbacks.current.onDismiss();
      }),
    [viewerId, authEpoch],
  );
  useLayoutEffect(() => {
    if (!authorized || !eligible || !message) {
      invalidateToasts({ viewerId, authEpoch, resource });
      return;
    }
    setToastScope(scope);
    publishToast({
      id: resource,
      scope,
      tone: stopped || unknown || unverified ? 'warning' : 'info',
      message,
      action: disabled
        ? undefined
        : { label: 'Deletion status', run: () => callbacks.current.onOpen() },
    });
  }, [
    authorized,
    eligible,
    disabled,
    scope,
    message,
    stopped,
    unknown,
    unverified,
    viewerId,
    authEpoch,
  ]);
}
