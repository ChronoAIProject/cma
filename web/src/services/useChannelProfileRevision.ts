import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Cmaeg } from '../api-client/cmaeg';
import type { ChannelConfigurationView, RevisionReceipt } from '../api-client/cmaeg/types';
import { ApiError, ValidationError } from '../api-client/errors';
import { channelResponseMatches } from './channelEvidence';
import {
  matchesRevisionReceipt,
  revisionProfile,
  type RevisionAction,
  type RevisionSubmission,
} from './channelProfileRevision';
import { eventWorkerProfileDigest } from './eventWorkerProfileDigest';
import type { Channel } from './channelTypes';
import { segment, serviceRequest, ServiceError, type Denied } from './client';
import { useChannelWriteGuard } from './useChannelWriteGuard';
import { useRelayCapabilities } from './RelayCapabilities';

export const gateway = new Cmaeg({
  baseUrl: '/api/event-gateway',
  requestTimeoutMs: 15_000,
  fetch: async (input, init) => {
    const response = await fetch(input, init);
    // Older proxies can return permission errors or missing routes before the gateway formats a problem.
    if ([401, 403, 404].includes(response.status)) {
      await response.body?.cancel();
      return Response.json(
        { status: response.status, title: 'Channel request unavailable' },
        { status: response.status },
      );
    }
    return response;
  },
});

type Availability =
  | { kind: 'observed'; view: ChannelConfigurationView }
  | { kind: 'loading' | 'verified_address' | 'unknown' | 'conflict' | 'unavailable' };
type Operation =
  | { kind: 'idle' }
  | { kind: 'sending' }
  | { kind: 'uncertain'; action: RevisionAction; replayConflict?: boolean }
  | { kind: 'conflict'; version: number }
  | { kind: 'refused' }
  | { kind: 'confirmed'; action: RevisionAction['kind']; receipt: RevisionReceipt };

function refusal(error: unknown, denied: Denied) {
  if (!(error instanceof ApiError || error instanceof ServiceError)) return false;
  if (error.status !== 401 && error.status !== 403) return false;
  denied(error.status);
  return true;
}

export function useChannelProfileRevision(
  channel: Channel,
  subject: string,
  writable: boolean,
  denied: Denied,
  onChanged: () => void,
) {
  const capabilities = useRelayCapabilities();
  const [sequence, setSequence] = useState(0);
  const readKey = JSON.stringify([
    channel.channel_id,
    channel.record_id,
    channel.version,
    channel.definition.profile_digest,
    writable,
    sequence,
  ]);
  const [observation, setObservation] = useState<{ key: string; result: Availability }>();
  const result: Availability =
    observation?.key === readKey ? observation.result : { kind: 'loading' };
  const [operation, setOperation] = useState<Operation>({ kind: 'idle' });
  const [receipt, setReceipt] = useState<RevisionReceipt>();
  const [confirmedVersion, setConfirmedVersion] = useState(0);
  const inFlight = useRef<AbortController | null>(null);
  const currentChannel = useRef(channel);
  useLayoutEffect(() => {
    currentChannel.current = channel;
  }, [channel]);
  useLayoutEffect(() => () => inFlight.current?.abort(), []);

  function refresh() {
    setSequence((value) => value + 1);
    onChanged();
  }

  const channelId = channel.channel_id;
  useEffect(() => {
    const controller = new AbortController();
    const signal = controller.signal;
    const observe = (result: Availability) => {
      if (!signal.aborted) setObservation({ key: readKey, result });
    };
    async function load() {
      try {
        const view = await gateway.getChannelConfigurationView(channelId, { signal });
        observe({ kind: 'observed', view });
      } catch (error) {
        if (signal.aborted) return;
        if (refusal(error, denied)) {
          observe({ kind: 'unavailable' });
          return;
        }
        if (error instanceof ApiError && error.status === 404) {
          // A missing view can only indicate legacy support if its parent channel is still readable.
          try {
            const expected = currentChannel.current;
            const address = await serviceRequest<Channel>(
              'event-gateway',
              `/v1/channels/${segment(channelId)}`,
              { signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]) },
            );
            observe({
              kind:
                address.channel_id === channelId &&
                address.version === expected.version &&
                channelResponseMatches(expected, address)
                  ? 'verified_address'
                  : 'unavailable',
            });
          } catch (readError) {
            if (signal.aborted) return;
            const inaccessible =
              refusal(readError, denied) ||
              (readError instanceof ServiceError && readError.status === 404);
            observe({ kind: inaccessible ? 'unavailable' : 'unknown' });
          }
          return;
        }
        observe({
          kind: error instanceof ApiError && error.status === 409 ? 'conflict' : 'unknown',
        });
      }
    }
    void load();
    return () => controller.abort();
  }, [channelId, denied, readKey]);

  const observed = result.kind === 'observed' ? result.view : undefined;
  const view =
    observed?.channel_id === channelId &&
    observed.record_id === channel.record_id &&
    observed.channel_version === channel.version &&
    observed.observed_at.trim().length > 0 &&
    Number.isFinite(Date.parse(observed.observed_at))
      ? observed
      : undefined;
  const profile = view ? revisionProfile(channel, view, subject) : undefined;
  const revision = view?.profile_revision;
  const aboveReceipt = channel.version >= confirmedVersion;
  const conflictResolved = operation.kind !== 'conflict' || channel.version > operation.version;
  const available =
    writable &&
    profile &&
    aboveReceipt &&
    conflictResolved &&
    view &&
    revision?.availability === 'ready' &&
    revision.reason_code === 'profile_revision_ready' &&
    revision.restrictions.length === 0 &&
    revision.baseline_complete === true &&
    Number.isSafeInteger(revision.current_revision) &&
    (revision.current_revision ?? 0) > 0 &&
    (revision.current_revision ?? 0) < Number.MAX_SAFE_INTEGER;
  const baselineAvailable = Boolean(
    writable &&
    profile &&
    aboveReceipt &&
    conflictResolved &&
    revision?.availability === 'baseline_required' &&
    revision.reason_code === 'profile_revision_baseline_required' &&
    revision.restrictions.every((reason) => reason === revision.reason_code) &&
    revision.baseline_complete !== true &&
    (revision.current_revision == null || revision.current_revision === 1),
  );
  const publishAvailable = Boolean(available);
  const canBaseline = useChannelWriteGuard(baselineAvailable);
  const canPublish = useChannelWriteGuard(publishAvailable);
  const retryAvailable =
    writable && (view !== undefined || result.kind === 'loading') && operation.kind === 'uncertain';
  const canRetry = useChannelWriteGuard(retryAvailable);

  const uncertainBaseline =
    operation.kind === 'uncertain' && operation.action.kind === 'baseline'
      ? operation.action
      : undefined;
  const matchingBaseline =
    uncertainBaseline !== undefined &&
    view !== undefined &&
    profile !== undefined &&
    view.channel_version > uncertainBaseline.version &&
    revision?.current_revision === uncertainBaseline.revision &&
    revision.profile_digest === uncertainBaseline.digest &&
    JSON.stringify(profile) === uncertainBaseline.profile;
  const baselineObserved =
    matchingBaseline && revision?.baseline_complete === true && publishAvailable;
  const baselineResumable =
    matchingBaseline && revision?.baseline_complete === false && baselineAvailable;

  async function send(
    submission: RevisionSubmission,
    retry = false,
  ): Promise<'digest_unavailable' | void> {
    if (inFlight.current) return;
    let action: RevisionAction | undefined;
    if (retry) {
      if (!canRetry() || operation.kind !== 'uncertain' || operation.action !== submission) return;
      action = operation.action;
    } else if (
      (submission.kind === 'baseline'
        ? !canBaseline() || (operation.kind === 'uncertain' && !baselineResumable)
        : !canPublish() || operation.kind === 'uncertain') ||
      (submission.kind === 'baseline' ? submission.version : submission.body.expected_version) !==
        currentChannel.current.version
    )
      return;
    const controller = new AbortController();
    inFlight.current = controller;
    setOperation({ kind: 'sending' });
    try {
      if (!action && submission.kind === 'publish') {
        const digest = await eventWorkerProfileDigest(submission.body.profile);
        if (controller.signal.aborted) return;
        // The channel and its write authority can change while Web Crypto prepares the request.
        if (!canPublish() || submission.body.expected_version !== currentChannel.current.version) {
          setOperation({ kind: 'idle' });
          return;
        }
        action = { ...submission, digest };
      }
      action ??= submission.kind === 'baseline' ? submission : undefined;
      if (!action) return;
      const options = { signal: controller.signal };
      const next =
        action.kind === 'baseline'
          ? await gateway.baselineChannelProfileRevisions(
              channelId,
              { expected_version: action.version },
              options,
            )
          : await gateway.publishChannelProfileRevision(channelId, action.body, options);
      if (controller.signal.aborted) return;
      if (!matchesRevisionReceipt(action, channelId, next)) {
        setOperation({ kind: 'uncertain', action });
        if (action.kind === 'baseline') refresh();
        return;
      }
      setConfirmedVersion(next.version);
      if (action.kind === 'publish') setReceipt(next);
      setOperation({ kind: 'confirmed', action: action.kind, receipt: next });
      refresh();
    } catch (error) {
      if (controller.signal.aborted) return;
      if (!action) {
        setOperation({ kind: 'idle' });
        return 'digest_unavailable';
      }
      const inaccessible = refusal(error, denied);
      if (error instanceof ApiError && error.status === 409 && error.code === 'conflict') {
        setOperation(
          retry
            ? { kind: 'uncertain', action, replayConflict: true }
            : {
                kind: 'conflict',
                version: action.kind === 'baseline' ? action.version : action.body.expected_version,
              },
        );
        refresh();
      } else if (
        !retry &&
        (inaccessible ||
          error instanceof ValidationError ||
          (error instanceof ApiError && [400, 404, 422].includes(error.status)))
      ) {
        setOperation({ kind: 'refused' });
        refresh();
      } else {
        setOperation({ kind: 'uncertain', action });
        if (action.kind === 'baseline') refresh();
      }
    } finally {
      inFlight.current = null;
    }
  }

  const availability =
    result.kind === 'verified_address'
      ? capabilities.status === 'loading'
        ? 'loading'
        : capabilities.sourceFeatures &&
            !capabilities.sourceFeatures.includes('channel_configuration_view_v1')
          ? 'legacy'
          : 'unknown'
      : result.kind === 'observed' && !view
        ? 'conflict'
        : result.kind;

  return {
    availability,
    view,
    profile,
    operation,
    receipt,
    baselineAvailable,
    baselineObserved,
    baselineResumable,
    retryAvailable,
    publishAvailable,
    refresh: () => {
      if (result.kind === 'verified_address') capabilities.retry?.();
      refresh();
    },
    send,
    clearOperation: () => setOperation({ kind: 'idle' }),
  };
}
