import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { RevisionReceipt } from '../api-client/cmaeg/types';
import { ApiError, ValidationError } from '../api-client/errors';
import {
  reportRevisionDenial,
  useProfileRevisionCommand,
  useProfileRevisionRead,
} from '../data/services/profileRevisions';
import {
  matchesRevisionReceipt,
  revisionProfile,
  type RevisionAction,
  type RevisionSubmission,
} from './channelProfileRevision';
import { eventWorkerProfileDigest } from './eventWorkerProfileDigest';
import type { Channel } from './channelTypes';
import { ServiceError, type Denied } from './client';
import { useChannelWriteGuard } from './useChannelWriteGuard';
import { useRelayCapabilities } from './RelayCapabilities';

type Operation =
  | { kind: 'idle' }
  | { kind: 'sending' }
  | { kind: 'uncertain'; action: RevisionAction; replayConflict?: boolean }
  | { kind: 'conflict'; version: number }
  | { kind: 'refused' }
  | { kind: 'confirmed'; action: RevisionAction['kind']; receipt: RevisionReceipt };

export function useChannelProfileRevision(
  channel: Channel,
  subject: string,
  writable: boolean,
  denied: Denied,
  onChanged: () => void,
) {
  const capabilities = useRelayCapabilities();
  const [sequence, setSequence] = useState(0);
  const observedRead = useProfileRevisionRead(channel, subject, writable, sequence);
  const error = observedRead.error;
  const status =
    error instanceof ApiError || error instanceof ServiceError ? error.status : undefined;
  const failure =
    status === 401 || status === 403 || status === 404
      ? 'unavailable'
      : status === 409
        ? 'conflict'
        : 'unknown';
  const result = observedRead.data ?? {
    kind: error ? failure : observedRead.enabled ? ('loading' as const) : ('unavailable' as const),
  };
  useEffect(() => {
    if (error) reportRevisionDenial(error, denied);
  }, [error, denied]);
  const [operation, setOperation] = useState<Operation>({ kind: 'idle' });
  const [receipt, setReceipt] = useState<RevisionReceipt>();
  const [confirmedVersion, setConfirmedVersion] = useState(0);
  const command = useProfileRevisionCommand(channel.channel_id);
  const submitting = useRef(false);
  const mounted = useChannelWriteGuard(true);
  const currentChannel = useRef(channel);
  useLayoutEffect(() => {
    currentChannel.current = channel;
  }, [channel]);

  function refresh() {
    setSequence((value) => value + 1);
    onChanged();
  }

  const channelId = channel.channel_id;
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
  const canRetryOnCurrentChannel = useChannelWriteGuard(
    writable && (view !== undefined || result.kind === 'loading'),
  );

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
    if (submitting.current) return;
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
    submitting.current = true;
    setOperation({ kind: 'sending' });
    const allowed = () => {
      if (retry) return canRetryOnCurrentChannel();
      return submission.kind === 'baseline'
        ? canBaseline() && submission.version === currentChannel.current.version
        : canPublish() && submission.body.expected_version === currentChannel.current.version;
    };
    try {
      if (!action && submission.kind === 'publish') {
        const digest = await eventWorkerProfileDigest(submission.body.profile);
        if (!mounted()) return;
        action = { ...submission, digest };
      }
      action ??= submission.kind === 'baseline' ? submission : undefined;
      if (!action) throw new Error('Missing profile revision action');
      const next = await command.run({ action, allowed });
      if (!mounted()) return;
      if (!next) {
        setOperation(retry ? { kind: 'uncertain', action } : { kind: 'idle' });
        return;
      }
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
      if (!mounted()) return;
      if (!action) {
        setOperation({ kind: 'idle' });
        return 'digest_unavailable';
      }
      const inaccessible = reportRevisionDenial(error, denied);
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
      submitting.current = false;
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
