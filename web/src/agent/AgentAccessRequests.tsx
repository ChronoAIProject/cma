import { createContext, useContext, useMemo, useRef, useState, type ReactNode } from 'react';
import type { CmaWebClient } from '../api/client';
import { useCmaClient, useProfileViewsClient } from '../api/context';
import type { SandboxStatus } from '../api/types';
import { useReadLease } from '../data/authorizedObservation';
import { usePickerScopeKey, usePickerServices } from '../data/profiles/pickers';
import { readStaleTime } from '../data/readPolicy';
import { useScheduledRead } from '../data/readScheduler';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { useTransientRead } from '../data/transientRead';
import { Alert } from '../ui/Alert';
import { AccessRequestDialog } from './AccessRequestDialog';
import type { AccessApprovalResume } from './accessApprovalEnvironment';
import { AccessOutcome, AccessReviewEntry } from './AccessRequestPresentation';
import { useObservedAccessRequest } from './accessPresentation';
import { approvedConnectionTarget, type AccessConversationSequence } from './accessRequests';
import type { AccessNotice, ObservedAccessNotification } from './externalEventMessage';
import { useAccessRequests } from './useAccessRequests';
import { useServiceConnections } from './scopeConnections';

interface AccessResult {
  readonly sequence: AccessConversationSequence | undefined;
  readonly content: ReactNode;
}

async function readAgentReach(
  client: CmaWebClient,
  agentId: string,
  signal: AbortSignal,
  cache?: RequestCache,
) {
  const detail = await client.readAgent(agentId, cache ? { signal, cache } : { signal });
  if (detail.id !== agentId) throw new Error('Agent identity changed during access review.');
  return { value: detail.reach, validUntil: Date.now() + readStaleTime('detail') };
}

type ReachSample = Awaited<ReturnType<typeof readAgentReach>>;

export type ApprovalSubmission = 'saving' | 'unconfirmed';

export const AccessConversation = createContext<
  | {
      readonly progress?: string;
      readonly outcome?: AccessResult;
      readonly controls: ReactNode;
    }
  | undefined
>(undefined);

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
  sandboxId,
  resume,
  running = false,
  eventRevision = '',
  children,
}: {
  readonly agentId: string;
  readonly owner?: string;
  readonly granted: readonly string[];
  readonly enabled: boolean;
  readonly sandboxStatus?: SandboxStatus;
  readonly sandboxId?: string;
  readonly resume?: AccessApprovalResume;
  readonly running?: boolean;
  readonly eventRevision?: string | number;
  readonly children?: ReactNode;
}) {
  const { requests, error, refresh, update } = useAccessRequests(
    agentId,
    owner,
    enabled,
    running,
    eventRevision,
  );
  const [submission, setSubmission] = useState<{
    readonly scope: string;
    readonly requestId: string;
    readonly phase: ApprovalSubmission;
  }>();
  const [dismissed, setDismissed] = useState<readonly string[]>([]);
  const [dismissedFailures, setDismissedFailures] = useState<readonly string[]>([]);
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
    enabled && children !== undefined && succeeded.length > 0 ? source : undefined,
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
    (outcome?.status === 'failed' && !dismissedFailures.includes(outcome.id) ? outcome : undefined);
  const open =
    request !== undefined && (request.status === 'failed' || !dismissed.includes(request.id));
  const closedConnection = useServiceConnections(
    open ? undefined : approvedConnectionTarget(request),
    owner,
    enabled && error === undefined,
  );
  const approval =
    request?.status === 'pending' &&
    submission?.scope === scope &&
    submission.requestId === request.id
      ? submission.phase
      : undefined;
  const progress =
    approval === 'saving'
      ? 'Saving approval…'
      : approval === 'unconfirmed'
        ? 'Approval could not be confirmed.'
        : sandboxStatus === 'active' &&
            (request?.status === 'applying' || request?.status === 'connecting') &&
            !closedConnection.needsConnection
          ? 'Applying access'
          : undefined;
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
  const reachIdentity = [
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
  ] as const;
  const reachScope = JSON.stringify(reachIdentity);
  const [checkedReach, setCheckedReach] = useState<{ scope: string; sample: ReachSample }>();
  const initial = checkedReach?.scope === reachScope ? checkedReach.sample : undefined;
  const { observation: reach } = useScheduledRead({
    identity: [...reachIdentity, resourceScopeId(initial)],
    resourceClass: 'detail',
    activity: 'idle',
    enabled: canReadReach,
    forgetOnDispose: true,
    initial,
    read: (signal) => readAgentReach(client, agentId, signal),
  });
  const reachSample = reach.kind === 'ready' && !reach.refreshing ? reach.result : undefined;
  const proofLive = useReadLease(reachSample?.validUntil);
  const confirmedGrants = proofLive ? reachSample?.value : undefined;
  const startRead = useTransientRead();
  const verifyReach = () => {
    const check = startRead(owner, (signal) => {
      if (!canReadReach) throw new Error('Agent reach cannot be verified.');
      return readAgentReach(client, agentId, signal, 'no-store');
    });
    return {
      cancel: check.cancel,
      get cancelled() {
        return check.cancelled;
      },
      result: check.result.then((sample) => {
        const previous = new Set(confirmedGrants);
        const current = new Set(sample.value);
        const unchanged =
          confirmedGrants !== undefined &&
          previous.size === current.size &&
          [...current].every((service) => previous.has(service));
        if (!unchanged && !check.cancelled) setCheckedReach({ scope: reachScope, sample });
        return unchanged;
      }),
    };
  };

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
      {request && !open && progress && approval !== 'unconfirmed' ? (
        <Alert tone="info">{progress}</Alert>
      ) : request && !open && (request.status === 'pending' || closedConnection.needsConnection) ? (
        <AccessReviewEntry
          kind={closedConnection.needsConnection ? 'connection' : approval ? 'retry' : 'approval'}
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
          sandboxId={sandboxId}
          granted={confirmedGrants ?? granted}
          confirmedGrants={confirmedGrants}
          verifyReach={verifyReach}
          sandboxStatus={sandboxStatus}
          resume={resume}
          onApprovalSubmission={(phase) =>
            setSubmission(phase && { scope, requestId: request.id, phase })
          }
          onUpdate={update}
          onRefresh={refresh}
          onClose={() => {
            const dismiss = request.status === 'failed' ? setDismissedFailures : setDismissed;
            dismiss((ids) => [...ids, request.id]);
          }}
          getReturnFocus={() =>
            reviewButton.current ?? document.querySelector<HTMLElement>('main h1')
          }
        />
      ) : null}
    </>
  );
  return children !== undefined ? (
    <AccessNotifications value={enabled ? notifications : undefined}>
      <AccessConversation value={enabled ? { progress, outcome: result, controls } : undefined}>
        {children}
      </AccessConversation>
    </AccessNotifications>
  ) : enabled ? (
    <>
      {result?.content}
      {controls}
    </>
  ) : null;
}
