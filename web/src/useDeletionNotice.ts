import { useState } from 'react';
import type { DeletionRequest } from './deletion';
import {
  readDismissedDeletionNotices,
  retainDismissedDeletionNotices,
} from './state/deletionNotice';
import { tabRecoveryGeneration } from './state/persisted';

export interface DeletionNoticeContext {
  readonly view: string;
  readonly environment: boolean;
  readonly agentId?: string;
}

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
    origin: {},
    announced: undefined as string | undefined,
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
      origin: {},
      announced: undefined,
      dismissed:
        scope.generation === generation && scope.viewerId === viewerId
          ? scope.dismissed
          : readDismissedDeletionNotices(viewerId),
      open: false,
    });
  } else if (scope.open && requests.length === 0) {
    setScope({ ...scope, open: false });
  }
  const eligible = requests.some((request) => !scope.dismissed.includes(identity(request)));
  const central =
    context.environment || requests.some((request) => identity(request) === scope.announced);
  return {
    origin: scope.origin,
    central: eligible && central,
    environment: eligible && !central,
    open: scope.open,
    openList: () => setScope((current) => ({ ...current, open: true })),
    closeList: () => setScope((current) => ({ ...current, open: false })),
    started: (request: DeletionRequest, origin: object) =>
      setScope((current) =>
        current.origin === origin ? { ...current, announced: identity(request) } : current,
      ),
    dismiss: () => {
      if (generation !== tabRecoveryGeneration()) return;
      const dismissed = [...new Set([...scope.dismissed, ...requests.map(identity)])];
      retainDismissedDeletionNotices(viewerId, dismissed);
      setScope((current) => ({ ...current, dismissed }));
    },
  };
}
