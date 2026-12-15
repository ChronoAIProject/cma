import { useRef, useState, type ReactNode } from 'react';
import { useProfileViewsClient } from '../api/context';
import type { SandboxStatus } from '../api/types';
import { usePickerScopeKey } from '../data/profiles/pickers';
import { Alert } from '../ui/Alert';
import { AccessRequestDialog } from './AccessRequestDialog';
import { AccessOutcome, AccessReviewEntry } from './AccessRequestPresentation';
import { useObservedAccessRequest } from './accessPresentation';
import type { AccessConversationSequence } from './accessRequests';
import { useAccessRequests } from './useAccessRequests';

interface AccessResult {
  readonly sequence: AccessConversationSequence | undefined;
  readonly content: ReactNode;
}

export function AgentAccessRequests({
  agentId,
  owner,
  granted,
  enabled,
  sandboxStatus,
  running = false,
  eventRevision = '',
  render,
}: {
  readonly agentId: string;
  readonly owner?: string;
  readonly granted: readonly string[];
  readonly enabled: boolean;
  readonly sandboxStatus?: SandboxStatus;
  readonly running?: boolean;
  readonly eventRevision?: string | number;
  readonly render?: (access: {
    readonly outcome: AccessResult | undefined;
    readonly controls: ReactNode;
  }) => ReactNode;
}) {
  const { requests, error, refresh, update } = useAccessRequests(
    agentId,
    owner,
    enabled,
    running,
    eventRevision,
  );
  const [dismissed, setDismissed] = useState<readonly string[]>([]);
  const reviewButton = useRef<HTMLButtonElement>(null);
  const active = requests.find((item) =>
    ['pending', 'connecting', 'applying'].includes(item.status),
  );
  const source = useProfileViewsClient()?.authoring;
  const scope = JSON.stringify([owner, agentId, usePickerScopeKey(source)]);
  const observed = useObservedAccessRequest(scope, active?.id);
  if (!enabled) return render?.({ outcome: undefined, controls: null }) ?? null;
  const outcome = requests.find((item) => item.id === observed);
  const request =
    active ??
    (outcome?.status === 'failed' && !dismissed.includes(outcome.id) ? outcome : undefined) ??
    requests.find((item) => item.status === 'failed' && !dismissed.includes(item.id));
  const open = request !== undefined && !dismissed.includes(request.id);
  const result =
    !active && (outcome?.status === 'succeeded' || outcome?.status === 'denied')
      ? {
          sequence: outcome.conversation_sequence,
          content: <AccessOutcome key={outcome.id} status={outcome.status} />,
        }
      : undefined;
  const controls = (
    <>
      {error ? <Alert tone="warning">Service access could not be loaded.</Alert> : null}
      {request && !open ? (
        <AccessReviewEntry
          buttonRef={reviewButton}
          onOpen={() => setDismissed((ids) => ids.filter((id) => id !== request.id))}
        />
      ) : null}
      {request ? (
        <AccessRequestDialog
          key={`${scope}:${request.id}`}
          open={open}
          request={request}
          owner={owner}
          granted={granted}
          grantsConfirmed={error === undefined}
          sandboxStatus={sandboxStatus}
          onUpdate={update}
          onRefresh={refresh}
          onClose={() => setDismissed((ids) => [...ids, request.id])}
          getReturnFocus={() =>
            reviewButton.current ?? document.querySelector<HTMLElement>('main h1')
          }
        />
      ) : null}
    </>
  );
  return render ? (
    render({ outcome: result, controls })
  ) : (
    <>
      {result?.content}
      {controls}
    </>
  );
}
