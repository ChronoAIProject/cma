import { createContext, useContext, useMemo, useRef, useState, type ReactNode } from 'react';
import { useProfileViewsClient } from '../api/context';
import type { SandboxStatus } from '../api/types';
import { usePickerScopeKey, usePickerServices } from '../data/profiles/pickers';
import { Alert } from '../ui/Alert';
import { AccessRequestDialog } from './AccessRequestDialog';
import { AccessOutcome, AccessReviewEntry } from './AccessRequestPresentation';
import { useObservedAccessRequest } from './accessPresentation';
import type { AccessConversationSequence } from './accessRequests';
import type { AccessNotice, ObservedAccessNotification } from './externalEventMessage';
import { useAccessRequests } from './useAccessRequests';

interface AccessResult {
  readonly sequence: AccessConversationSequence | undefined;
  readonly content: ReactNode;
}

export const AccessNotifications = createContext<
  ReadonlyMap<string, ObservedAccessNotification> | undefined
>(undefined);
export const DisplayedAccessNotices = createContext<ReadonlyMap<string, AccessNotice> | undefined>(
  undefined,
);

function AccessSuccess({ requestId }: { readonly requestId: string }) {
  const displayed = useContext(DisplayedAccessNotices);
  for (const notice of displayed?.values() ?? []) {
    if (notice.requestId === requestId) return null;
  }
  return <AccessOutcome status="succeeded" />;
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
  const succeeded = useMemo(
    () =>
      requests.filter(
        (item) =>
          item.agent_id === agentId &&
          item.status === 'succeeded' &&
          item.conversation_sequence !== undefined &&
          item.services.every((id) => granted.includes(id)),
      ),
    [agentId, granted, requests],
  );
  const { data: catalogue } = usePickerServices(
    enabled && render && succeeded.length > 0 ? source : undefined,
  );
  const notifications = useMemo(() => {
    const result = new Map<string, ObservedAccessNotification>();
    if (!catalogue) return result;
    const names = new Map(catalogue.map(({ id, name }) => [id, name.trim()]));
    for (const item of succeeded) {
      const labels = item.services.map((id) => names.get(id));
      if (item.conversation_sequence !== undefined && labels.every(Boolean)) {
        result.set(item.id, {
          afterSequence: item.conversation_sequence,
          proposedServices: item.services,
          label: labels.join(', '),
        });
      }
    }
    return result;
  }, [catalogue, succeeded]);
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
          content:
            outcome.status === 'succeeded' ? (
              <AccessSuccess key={outcome.id} requestId={outcome.id} />
            ) : (
              <AccessOutcome key={outcome.id} status="denied" />
            ),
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
    <AccessNotifications value={enabled ? notifications : undefined}>
      {render(enabled ? { outcome: result, controls } : { outcome: undefined, controls: null })}
    </AccessNotifications>
  ) : enabled ? (
    <>
      {result?.content}
      {controls}
    </>
  ) : null;
}
