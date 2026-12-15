import { useRef, useState, type ReactNode } from 'react';
import type { CmaWebClient } from '../api/client';
import { useCmaClient, useProfileViewsClient } from '../api/context';
import type { SandboxStatus } from '../api/types';
import { useReadLease } from '../data/authorizedObservation';
import { usePickerScopeKey } from '../data/profiles/pickers';
import { readStaleTime } from '../data/readPolicy';
import { useScheduledRead } from '../data/readScheduler';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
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

async function readAgentReach(client: CmaWebClient, agentId: string, signal: AbortSignal) {
  const detail = await client.readAgent(agentId, { signal });
  if (detail.id !== agentId) throw new Error('Agent identity changed during access review.');
  return { value: detail.reach, validUntil: Date.now() + readStaleTime('detail') };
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
  const outcome = requests.find((item) => item.id === observed);
  const request =
    active ??
    (outcome?.status === 'failed' && !dismissed.includes(outcome.id) ? outcome : undefined) ??
    requests.find((item) => item.status === 'failed' && !dismissed.includes(item.id));
  const open = request !== undefined && !dismissed.includes(request.id);
  const client = useCmaClient();
  const authority = useResourceAuthority();
  const requestId = open && request.status === 'pending' ? request.id : undefined;
  const canReadReach =
    enabled &&
    requestId !== undefined &&
    error === undefined &&
    owner !== undefined &&
    authority.enabled &&
    (authority.subject === undefined || authority.subject === owner);
  const reviewRequestId = canReadReach ? requestId : undefined;
  const [reachReview, setReachReview] = useState({ requestId: reviewRequestId });
  if (reachReview.requestId !== reviewRequestId) setReachReview({ requestId: reviewRequestId });
  const { observation: reach } = useScheduledRead({
    identity: [
      authority.subject ?? owner ?? null,
      authority.epoch,
      'manager',
      'agent',
      agentId,
      'access-review-reach',
      resourceScopeId(client),
      resourceScopeId(reachReview),
      request?.github_approval?.scope_revision ?? null,
      JSON.stringify([...granted].sort()),
    ],
    resourceClass: 'detail',
    activity: 'idle',
    enabled: canReadReach,
    forgetOnDispose: true,
    read: (signal) => readAgentReach(client, agentId, signal),
  });
  const reachSample = reach.kind === 'ready' && !reach.refreshing ? reach.result : undefined;
  const proofLive = useReadLease(reachSample?.validUntil);
  const confirmedGrants = proofLive ? reachSample?.value : undefined;

  if (!enabled) return render?.({ outcome: undefined, controls: null }) ?? null;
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
          granted={confirmedGrants ?? granted}
          confirmedGrants={confirmedGrants}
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
