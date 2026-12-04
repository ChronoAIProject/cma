import { focusTarget } from '../ui/focus';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useId, useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { formatActivityTimestamp } from './ChannelActivityStatus';
import type { Channel } from './channelTypes';
import type { Denied } from './client';
import { object } from './channelForm/model';
import { validateProfile } from './channelForm/profileIdentifiers';
import { channelNodes } from './channelTopology';
import { PartitionComparison } from './PartitionComparison';
import { revisionFields } from './channelProfileRevision';
import {
  ProfileRevisionFields,
  projectRevision,
  revisionDraft,
  RevisionChanges,
  type RevisionDraft,
} from './ProfileRevisionFields';
import { useChannelProfileRevision } from './useChannelProfileRevision';
import type { ChannelConfigurationView } from '../api-client/cmaeg/types';
import './ProfileRevisionPanel.css';

const availabilityText: Record<string, string> = {
  ready: 'Future partition publishing is available.',
  baseline_required: 'Record the current assignments before the first publication.',
  disabled: 'Future partition publishing is disabled by the service.',
  unsupported: 'Publishing requires a CMA profile target with conversation affinity.',
  restricted: 'Future partition publishing is restricted.',
  unknown: 'Publishing availability could not be verified.',
};
const restrictionText: Record<string, string> = {
  channel_creation_incomplete: 'Finish setting up the channel to publish.',
  channel_mutation_pending: 'A channel change is awaiting confirmation.',
  profile_revision_capacity_reached: 'This channel has reached its retained revision limit.',
  profile_revision_custody_unavailable:
    'The service could not verify that it can safely record this change.',
};

interface Props {
  channel: Channel;
  subject: string;
  writable: boolean;
  denied: Denied;
  onChanged: () => void;
}

export function ProfileRevisionPanel(props: Props) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [visited, setVisited] = useState(false);
  const owner = object(props.channel.definition.owner);
  const identity = JSON.stringify([
    props.subject,
    props.channel.channel_id,
    props.channel.record_id,
    owner.subject,
    owner.kind,
  ]);
  return (
    <section className="profile-revision-panel" aria-labelledby={id}>
      <h2 id={id}>Future partition configuration</h2>
      <Button
        variant="outline"
        aria-expanded={open}
        aria-controls={`${id}-details`}
        onClick={() => {
          setVisited(true);
          setOpen(!open);
        }}
      >
        {open ? 'Hide configuration and partition check' : 'Show configuration and partition check'}
      </Button>
      <div id={`${id}-details`} hidden={!open}>
        {visited ? <ProfileRevisionEditor key={identity} {...props} active={open} /> : null}
      </div>
    </section>
  );
}

function ProfileRevisionEditor({
  channel,
  subject,
  writable,
  denied,
  onChanged,
  active,
}: Props & { active: boolean }) {
  const state = useChannelProfileRevision(channel, subject, writable, denied, onChanged);
  const { view, profile, operation, receipt } = state;
  const revision = view?.profile_revision;
  const [draft, setDraft] = useState<RevisionDraft>();
  const [key, setKey] = useState('');
  const [baselineConsent, setBaselineConsent] = useState<ChannelConfigurationView>();
  const baselineConfirmed = view !== undefined && baselineConsent === view;
  const [baselineStarted, setBaselineStarted] = useState(false);
  const [error, setError] = useState<string>();
  const errorId = useId();
  const errorRef = useRef<HTMLParagraphElement>(null);
  const busy = operation.kind === 'sending';
  const uncertain = operation.kind === 'uncertain';
  const locked = busy || uncertain;
  const uncertainBaseline = uncertain && operation.action.kind === 'baseline';
  const baselineEditable = state.baselineAvailable && (!locked || state.baselineResumable);
  const resumeConfirmed = state.baselineResumable && baselineConfirmed;
  const staleDraft = draft !== undefined && draft.version !== channel.version;
  const fields = revision?.editable_fields ?? draft?.fields ?? [];
  const proposed = draft ? projectRevision(draft, fields) : undefined;
  const changed = draft && proposed && JSON.stringify(draft.base) !== JSON.stringify(proposed);
  const [prepared, setPrepared] = useState(false);
  const canStart =
    state.publishAvailable &&
    profile != null &&
    Object.values(revisionFields).some((field) => fields.includes(field)) &&
    !locked;
  const canPublish = canStart && !staleDraft && changed;
  const baselineVisible =
    baselineStarted || baselineConfirmed || revision?.availability === 'baseline_required';

  function startDraft() {
    if (!canStart || !profile) return;
    setPrepared(true);
    setDraft(revisionDraft(profile, channel.version, fields));
    setKey('');
    setError(undefined);
    state.clearOperation();
  }

  function baseline() {
    if (!baselineEditable || !baselineConfirmed || !revision || !profile) return;
    setBaselineStarted(true);
    setBaselineConsent(undefined);
    void state.send({
      kind: 'baseline',
      version: channel.version,
      revision: revision.current_revision ?? 1,
      digest: revision.profile_digest,
      profile: JSON.stringify(profile),
    });
  }

  function publish() {
    if (uncertain && operation.action.kind === 'publish') {
      void state.send(operation.action, true);
      return;
    }
    if (!canPublish || !draft || !proposed || !revision?.current_revision) return;
    setError(undefined);
    try {
      validateProfile({ profile: proposed });
      if (!key.trim() || key.trim() !== key)
        throw new Error('Enter a new scoped Agent key without surrounding whitespace.');
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'Review the proposed configuration.');
      // The alert remains mounted so keyboard users can reach each field again.
      focusTarget(errorRef.current);
      return;
    }
    const submittedKey = key;
    setKey('');
    void state
      .send({
        kind: 'publish',
        body: { expected_version: draft.version, profile: proposed, agent_key: submittedKey },
        revision: revision.current_revision,
      })
      .then((result) => {
        if (result === 'digest_unavailable') {
          setError(
            'The proposed configuration could not be verified. Review it before trying again.',
          );
          focusTarget(errorRef.current);
        }
      });
  }

  const availability = revision?.availability ?? 'unknown';
  const stamp = formatActivityTimestamp(view?.observed_at);
  const status =
    state.availability === 'loading'
      ? 'Checking publishing availability…'
      : state.availability === 'legacy'
        ? 'This gateway only provides saved configuration. Publishing availability is unverified.'
        : state.availability === 'unavailable'
          ? 'The channel configuration is unavailable.'
          : state.availability === 'conflict'
            ? 'The channel and its configuration view differ. Refresh before making changes.'
            : revision &&
                (availability === 'ready' || availability === 'baseline_required') &&
                !(state.publishAvailable || state.baselineAvailable)
              ? 'Publishing is paused until the current owner and saved configuration can be verified.'
              : availabilityText[availability];
  const restrictions = [
    ...new Set([revision?.reason_code, ...(revision?.restrictions ?? [])]),
  ].flatMap((reason) =>
    reason && Object.hasOwn(restrictionText, reason) ? [restrictionText[reason]] : [],
  );
  const provider = channel.definition.provider;
  const affinity = object(object(channel.definition.profile).environment).session_affinity;
  const consumers = channelNodes(channel).consumers.flatMap((node) =>
    node.selection.kind === 'consumer'
      ? [
          {
            id: node.selection.id,
            label: node.detail === 'Default consumer' ? 'Default consumer' : node.title,
          },
        ]
      : [],
  );
  return (
    <div className="profile-revision-form">
      <p>
        Publish a new default for the channel’s default consumer. It applies when a partition is
        first assigned after publication.
      </p>
      <ul>
        <li>
          Existing assignments and admitted work keep their configuration, including partitions that
          are still waiting for an Agent.
        </li>
        <li>
          Existing Agents and other consumers keep their settings. Producers keep their URLs, routes
          and credentials.
        </li>
        <li>
          The new default needs a new scoped Agent key. Earlier assignments keep their original
          binding and key.
        </li>
      </ul>
      <AsyncStatus live="polite">
        <p>{status}</p>
        {restrictions.map((reason) => (
          <p key={reason}>{reason}</p>
        ))}
        {provider?.target?.type === 'existing_agent' ? (
          <p>This channel targets an existing Agent.</p>
        ) : null}
        {affinity === 'source_user' ? <p>This channel uses source-user affinity.</p> : null}
        {view && stamp ? (
          <p>
            Version {view.channel_version} · observed{' '}
            <time dateTime={view.observed_at}>{stamp}</time>
          </p>
        ) : null}
        {revision?.current_revision != null ? (
          <p>
            Saved default revision {revision.current_revision} · {revision.profile_digest}
          </p>
        ) : null}
      </AsyncStatus>
      <Button variant="outline" onClick={state.refresh}>
        Refresh configuration evidence
      </Button>
      {operation.kind === 'confirmed' && operation.action === 'baseline' ? (
        <AsyncStatus as="p" live="polite">
          Baseline confirmed at channel version {operation.receipt.version}. Existing assignments
          keep their configuration.
        </AsyncStatus>
      ) : null}
      {receipt ? (
        <AsyncStatus live="polite" as="section" aria-label="Publication receipt">
          <h3>Publication receipt</h3>
          <p>
            Channel version {receipt.version} · Profile revision {receipt.profile_revision}
          </p>
          <p>{receipt.profile_digest}</p>
          <p>
            Baseline complete. This publication applies to future first assignments for the default
            consumer.
          </p>
        </AsyncStatus>
      ) : null}
      {busy ? <AsyncStatus kind="loading" message="Waiting for the operation receipt…" /> : null}
      {uncertain ? (
        <p role="alert">
          The operation result is unconfirmed.{' '}
          {operation.replayConflict
            ? 'The service reported a conflict for the original request. Review the refreshed channel configuration.'
            : state.baselineResumable || state.baselineObserved
              ? 'The original baseline receipt is still unavailable.'
              : 'Retry the original request.'}{' '}
          {operation.action.kind === 'publish'
            ? 'Leaving this channel clears the key needed for an exact retry.'
            : ''}
        </p>
      ) : null}
      {operation.kind === 'conflict' ? (
        <p role="alert">
          The channel version changed. Review the refreshed configuration before preparing a new
          request.
        </p>
      ) : null}
      {operation.kind === 'refused' ? (
        <p role="alert">
          The service refused the change. Check availability and the required configuration before
          trying again.
        </p>
      ) : null}
      {baselineVisible ? (
        <div className="profile-revision-form">
          <label className="profile-revision-check">
            <input
              type="checkbox"
              checked={baselineConfirmed}
              onFocus={() => setBaselineStarted(true)}
              aria-disabled={!baselineEditable}
              onChange={(event) => {
                if (baselineEditable) setBaselineConsent(event.target.checked ? view : undefined);
              }}
            />
            {state.baselineResumable
              ? `Continue recording the baseline at channel version ${channel.version}.`
              : 'Record the current configuration for existing assignments.'}
          </label>
          <Button
            variant="outline"
            aria-disabled={
              !state.baselineObserved &&
              !resumeConfirmed &&
              (uncertainBaseline ? !state.retryAvailable : !baselineEditable || !baselineConfirmed)
            }
            onFocus={() => setBaselineStarted(true)}
            onClick={() => {
              if (state.baselineObserved) state.clearOperation();
              else if (resumeConfirmed) baseline();
              else if (uncertainBaseline) void state.send(operation.action, true);
              else baseline();
            }}
          >
            {state.baselineObserved
              ? 'Continue with the observed baseline'
              : resumeConfirmed
                ? 'Confirm continuing the baseline'
                : uncertainBaseline
                  ? 'Retry original baseline'
                  : 'Confirm partition baseline'}
          </Button>
          {state.baselineObserved ? (
            <AsyncStatus as="p" live="polite">
              The current channel shows a completed baseline. The earlier operation receipt is still
              unavailable.
            </AsyncStatus>
          ) : null}
        </div>
      ) : null}
      {canStart || prepared ? (
        <div className="profile-revision-form">
          <Button
            variant="outline"
            aria-disabled={!canStart}
            onClick={startDraft}
            onFocus={() => setPrepared(true)}
          >
            {draft
              ? 'Start from current saved configuration'
              : 'Prepare future partition configuration'}
          </Button>
          {draft && proposed ? (
            <form
              className="profile-revision-form"
              onSubmit={(event) => {
                event.preventDefault();
                publish();
              }}
            >
              {staleDraft ? (
                <AsyncStatus as="p" live="polite">
                  This draft was prepared at version {draft.version}. Start from the current saved
                  configuration before publishing.
                </AsyncStatus>
              ) : null}
              <ProfileRevisionFields
                draft={draft}
                fields={fields}
                locked={locked || staleDraft || !state.publishAvailable}
                onChange={setDraft}
              />
              <RevisionChanges before={draft.base} after={proposed} />
              <label>
                New scoped Agent key
                <Input
                  value={key}
                  type="password"
                  autoComplete="off"
                  readOnly={locked || staleDraft || !state.publishAvailable}
                  aria-describedby={error ? errorId : undefined}
                  onChange={(event) => setKey(event.target.value)}
                />
              </label>
              <p id={errorId} ref={errorRef} tabIndex={-1} role={error ? 'alert' : undefined}>
                {error}
              </p>
              <Button
                type="submit"
                variant="primary"
                aria-disabled={
                  uncertain && operation.action.kind === 'publish'
                    ? !state.retryAvailable
                    : !canPublish
                }
              >
                {uncertain && operation.action.kind === 'publish'
                  ? 'Retry original publication'
                  : 'Publish for future partitions'}
              </Button>
            </form>
          ) : null}
        </div>
      ) : null}
      <PartitionComparison
        channelId={channel.channel_id}
        record={channel.record_id}
        subject={subject}
        version={channel.version}
        active={active}
        consumers={consumers}
        denied={denied}
      />
    </div>
  );
}
