import { focusTarget } from '../ui/focus';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import type { cmaeg } from '@cma/client';
import { usePartitionRead } from '../data/services/partitions';
import { partitionResetStorageKey, writeChannelRecord } from '../state/channels';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import actions from './ServiceActions.module.css';
import { InlineConfirm } from '../ui/InlineConfirm';
import { Picker } from '../ui/Picker';
import { TextField } from './studio/FieldControls';
import { can, ServiceError, type Denied, type ServiceSession } from './client';
import {
  clearResetIntent,
  readResetIntent,
  resetPartition,
  resetRefusal,
  resetRefusalMessage,
  validPartitionKey,
} from './partitionRecovery';
import type { Channel } from './channelTypes';
import { useChannelWriteGuard } from './useChannelWriteGuard';

type Inspection = cmaeg.PartitionInspection;
type Retained = ReturnType<typeof readResetIntent>;
type Consumer = { readonly id: string; readonly label: string; readonly borrowed: boolean };

export function ChannelPartitionRecovery({
  channel,
  session,
  active,
  writable,
  consumers,
  requested,
  denied,
}: {
  readonly channel: Channel;
  readonly session: ServiceSession;
  readonly active: boolean;
  readonly writable: boolean;
  readonly consumers: readonly Consumer[];
  readonly requested?: { readonly consumer: string };
  readonly denied: Denied;
}) {
  const id = useId();
  const details = useRef<HTMLDetailsElement>(null);
  const summary = useRef<HTMLElement>(null);
  const inspectButton = useRef<HTMLButtonElement>(null);
  const resetButton = useRef<HTMLButtonElement>(null);
  const restoreResetButton = useRef(false);
  const resetFocusOrigin = useRef<HTMLButtonElement | null>(null);
  const storageKey = partitionResetStorageKey(
    session.subject,
    channel.record_id,
    channel.channel_id,
  );
  const [saved] = useState(() => {
    try {
      return { intent: readResetIntent(storageKey), unavailable: false };
    } catch {
      return { intent: undefined, unavailable: true };
    }
  });
  const [retained, setRetained] = useState<Retained>(saved.intent);
  const [target, setTarget] = useState<{ consumer: string; key: string }>({
    consumer:
      (saved.intent ? (saved.intent.request.consumer_id ?? 'default') : requested?.consumer) ??
      consumers[0]?.id ??
      '',
    key: saved.intent?.request.partition_key ?? '',
  });
  const [confirmation, setConfirmation] = useState<Inspection>();
  const [message, setMessage] = useState<{ text: string; success?: boolean }>();
  const [operation, setOperation] = useState<'inspect' | 'reset'>();
  const busy = operation !== undefined;
  const resetting = operation === 'reset';
  const running = useRef(false);
  const consumer = consumers.find((item) => item.id === target.consumer);
  const canReset = useChannelWriteGuard(active && writable && can(session, 'channels:update'));
  const inspectAllowed = active && can(session, 'channels:read');
  const canInspect = useChannelWriteGuard(inspectAllowed);
  const partition = usePartitionRead(
    {
      subject: session.subject,
      record: channel.record_id,
      channel: channel.channel_id,
      version: channel.version,
    },
    'recovery',
    inspectAllowed,
  );
  const [observed, setInspection] = useState<{
    authority: typeof partition.authority;
    value: Inspection;
  }>();
  const inspection =
    partition.enabled && observed?.authority === partition.authority ? observed.value : undefined;
  const resetAllowed = active && writable && can(session, 'channels:update') && !saved.unavailable;
  const advice = inspection?.reset_advice;
  const assignedProfile = inspection?.assigned_profile_digest;
  const currentProfile = inspection?.desired_profile_drift?.profile_digest;
  const profileChanged =
    !consumer?.borrowed &&
    Boolean(assignedProfile && currentProfile && assignedProfile !== currentProfile);
  const canConfirm =
    advice?.eligible === true &&
    advice.reason === null &&
    Number.isSafeInteger(channel.version) &&
    channel.version > 0 &&
    consumer &&
    !consumer.borrowed;
  const reviewingReset = resetAllowed && !retained && canConfirm && confirmation === inspection;

  useEffect(() => {
    if (requested && active && details.current) {
      details.current.open = true;
      focusTarget(summary.current);
    }
  }, [requested, active]);

  useLayoutEffect(() => {
    const origin = resetFocusOrigin.current;
    if (busy || !message || !origin) return;
    resetFocusOrigin.current = null;

    // Disabling or removing the reset button can drop focus to the document.
    // Leave focus alone if the owner has already moved to another control.
    const focused = document.activeElement;
    if (active && details.current?.open && (focused === origin || focused === document.body)) {
      const inspect = inspectButton.current;
      focusTarget(inspect && !inspect.disabled ? inspect : summary.current);
    }
  }, [active, busy, message]);

  useLayoutEffect(() => {
    if (reviewingReset || !restoreResetButton.current) return;
    restoreResetButton.current = false;
    if (active && details.current?.open) focusTarget(resetButton.current);
  }, [active, reviewingReset]);

  function cancelReset() {
    restoreResetButton.current = true;
    setConfirmation(undefined);
  }

  function edit(next: typeof target) {
    setTarget(next);
    setConfirmation(undefined);
    setInspection(undefined);
    setMessage(undefined);
  }

  function deniedIfNeeded(error: unknown) {
    if (error instanceof ServiceError && (error.status === 401 || error.status === 403))
      denied(error.status);
  }

  async function inspect() {
    if (
      !partition.enabled ||
      !canInspect() ||
      running.current ||
      !consumer ||
      !validPartitionKey(target.key)
    )
      return;
    running.current = true;
    setOperation('inspect');
    setConfirmation(undefined);
    setInspection(undefined);
    setMessage(undefined);
    try {
      const value = await partition.read(target.key, consumer.id);
      if (value && canInspect()) setInspection({ authority: partition.authority, value });
    } catch (error) {
      deniedIfNeeded(error);
      setMessage({
        text:
          error instanceof ServiceError && error.status === 404
            ? 'No accessible mapping was found. Check the exact partition key and consumer.'
            : 'The partition could not be inspected. Check channel access and try again.',
      });
    } finally {
      running.current = false;
      setOperation(undefined);
    }
  }

  async function reset(trigger: HTMLButtonElement) {
    if (!canReset() || saved.unavailable || running.current || (!retained && !reviewingReset))
      return;
    setConfirmation(undefined);
    resetFocusOrigin.current = document.activeElement === trigger ? trigger : null;
    if (resetFocusOrigin.current) {
      const inspect = inspectButton.current;
      focusTarget(inspect && !inspect.disabled ? inspect : summary.current);
    }
    running.current = true;
    setOperation('reset');
    setMessage(undefined);
    let intent: Retained;
    let replay = false;
    try {
      intent = readResetIntent(storageKey);
      replay = Boolean(intent);
      if (retained && !intent) {
        setRetained(undefined);
        setInspection(undefined);
        setMessage({ text: 'The saved reset request changed. Inspect the current mapping again.' });
        running.current = false;
        setOperation(undefined);
        return;
      }
      if (!intent && inspection) {
        intent = {
          key: crypto.randomUUID(),
          conversation: inspection.transport_conversation_id,
          request: {
            partition_key: target.key,
            expected_version: channel.version,
            expected_agent_id: inspection.mapping.agent_id,
            ...(target.consumer === 'default' ? {} : { consumer_id: target.consumer }),
          },
        };
        writeChannelRecord(storageKey, intent);
      }
      setRetained(intent);
      if (!intent) throw new Error('Missing reset request');
    } catch {
      setMessage({ text: 'This browser could not retain the request. Reset was not sent.' });
      running.current = false;
      setOperation(undefined);
      return;
    }
    try {
      await resetPartition(channel.channel_id, intent);
      let cleanupNotice = '';
      try {
        clearResetIntent(storageKey, intent.key);
        setRetained(undefined);
      } catch {
        cleanupNotice = ' This browser still has the saved request.';
      }
      setMessage({
        text:
          'A successor Agent is reserved. Send a new event to start it. Earlier events keep their original mapping.' +
          cleanupNotice,
        success: true,
      });
    } catch (error) {
      deniedIfNeeded(error);
      const refusal = resetRefusal(error);
      if (refusal && !replay) {
        try {
          clearResetIntent(storageKey, intent.key);
          setRetained(undefined);
        } catch {
          setMessage({ text: `${refusal} This browser could not clear the saved request.` });
          return;
        }
      }
      setMessage({
        text: refusal
          ? replay
            ? `${refusal} The earlier reset still needs confirmation.`
            : refusal
          : 'The reset outcome is unknown. Retry the original request to recover its receipt.',
      });
    } finally {
      setInspection(undefined);
      running.current = false;
      setOperation(undefined);
    }
  }

  const status = inspection?.mapping.agent_status;
  return (
    <details ref={details} className="channel-activity__details">
      <summary ref={summary}>Partition recovery</summary>
      <div className={`channel-partition-recovery ${actions.actionGrid}`}>
        <div className="channel-value-field">
          <label htmlFor={`${id}-consumer`}>Consumer</label>
          <Picker
            id={`${id}-consumer`}
            label="Consumer"
            value={target.consumer}
            disabled={busy}
            options={consumers.map(({ id: value, label }) => ({ value, label }))}
            onChange={(value) => edit({ ...target, consumer: value })}
          />
        </div>
        <div className={`service-form ${actions.actionGrid}`}>
          <TextField
            label="Exact partition key"
            value={target.key}
            multiline
            maxLength={8192}
            hint="Use the value selected by the channel’s partition rule. For an event-subject rule, use the original event subject."
            {...(busy
              ? { readOnly: true }
              : { onChange: (key: string) => edit({ ...target, key }) })}
          />
        </div>
        <div>
          <Button
            variant="outline"
            size="sm"
            ref={inspectButton}
            disabled={!partition.enabled || !consumer || !validPartitionKey(target.key)}
            aria-disabled={busy || undefined}
            onClick={() => void inspect()}
          >
            Inspect partition
          </Button>
        </div>
        {inspection ? (
          <Alert tone="info" title="Partition inspected">
            <p>
              Mapped Agent <code>{inspection.mapping.agent_id}</code>
            </p>
            {profileChanged ? (
              <p>
                This partition is assigned to a different profile revision from the current channel
                profile.
              </p>
            ) : null}
            {consumer?.borrowed ? (
              <p>
                This consumer borrows an existing Agent. Manage that Agent or update the consumer
                configuration.
              </p>
            ) : canConfirm ? (
              <p>
                The mapped Agent is deleted.
                {resetAllowed
                  ? ' Reset reserves a successor for future events.'
                  : ' A channel owner with update access can request a reset.'}
              </p>
            ) : status === 'deleted' ? (
              <>
                <p>The mapped Agent is deleted.</p>
                <p>
                  {(advice?.eligible === false && resetRefusalMessage(advice.reason)) ||
                    'The gateway could not verify reset eligibility. Inspect the partition again.'}
                </p>
              </>
            ) : status === null ? (
              <p>
                The mapping has no retained Agent deletion record. Contact the service operator.
              </p>
            ) : status === undefined ? (
              <p>
                The mapping did not report the Agent status. Check its lifecycle before trying
                again.
              </p>
            ) : (
              <p>Mapped Agent status: {status}. Check its lifecycle before trying again.</p>
            )}
          </Alert>
        ) : null}
        {saved.unavailable ? (
          <Alert tone="warning">This browser could not read the saved reset request.</Alert>
        ) : null}
        <AsyncStatus as="p" live="polite" className={resetting ? undefined : 'sr-only'}>
          {resetting ? 'Resetting partition…' : null}
        </AsyncStatus>
        {!resetting && retained ? (
          <Alert tone="warning">
            A previous reset is awaiting confirmation. Retrying uses its original partition, Agent,
            version and key.
          </Alert>
        ) : null}
        {message ? (
          <Alert tone={message.success ? 'success' : 'warning'}>{message.text}</Alert>
        ) : null}
        {reviewingReset ? (
          <InlineConfirm
            question={
              profileChanged
                ? 'Reserve a successor Agent using the current channel profile? Earlier events keep their original mapping.'
                : 'Reserve a successor Agent for future events in this partition? Earlier events keep their original mapping.'
            }
            confirmLabel="Confirm reset"
            onCancel={cancelReset}
            onConfirm={(event) => void reset(event.currentTarget)}
            autoFocusCancel
          />
        ) : !resetting && resetAllowed && (retained || canConfirm) ? (
          <div>
            <Button
              ref={resetButton}
              variant={retained ? 'outline' : 'danger'}
              aria-disabled={busy || undefined}
              onClick={(event) => {
                if (retained) void reset(event.currentTarget);
                else setConfirmation(inspection);
              }}
            >
              {retained ? 'Retry original reset' : 'Reset deleted partition'}
            </Button>
          </div>
        ) : null}
      </div>
    </details>
  );
}
