import { Presence, usePresenceExiting } from '../ui/Presence';
import { useLayoutEffect, useRef, useState } from 'react';
import { createRequestCancellation, ApiError, type Launch, type TriggerPreview } from '@cma/client';
import { Button } from '../ui/Button';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import type { ActionOutcome } from '../ui/actions/types';
import {
  checkCredentialRecoveryOwner,
  CredentialAccountError,
  credentialSetupMessage,
  needsSandboxCredentialSetup,
} from '../auth/credentialSetup';
import { SandboxCredentialSetup } from '../auth/SandboxCredentialSetup';
import { routePath } from '../routing/routes';
import { Modal } from '../ui/Modal';
import { RefusalNotice } from '../ui/RefusalNotice';
import { needNames, needOrder, publicCopy } from '../vocabulary/needs';
import { refusal } from '../vocabulary/errors';
import type { Refusal } from '../vocabulary/limits';
import { connectionCopy } from '../vocabulary/connect';
import type { PublicClient } from './client';
import { isUnsettledCommand } from './admission';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import type { ConnectionTarget } from '../connections/client';
import { Details, SoftwareDetails } from './Details';
import {
  clearDraftRecovery,
  assertDraftRecovery,
  DraftRecoveryChangedError,
  readDraftRecoverySnapshot,
  replaceDraftRecovery,
  type DraftCredentialRecovery,
  type DraftRecoverySnapshot,
  type DraftStartCommand,
} from './draftRecovery';

function loadRecovery(id: string) {
  try {
    return { snapshot: readDraftRecoverySnapshot(id), blocked: false };
  } catch {
    return { snapshot: undefined, blocked: true };
  }
}

export function ReviewCard({
  client,
  record,
  preview,
  expectedSubject,
  onChanged,
  onClose,
}: {
  readonly client: PublicClient;
  readonly record: Launch;
  readonly preview?: TriggerPreview;
  readonly expectedSubject?: string;
  readonly onChanged: (value: Launch) => void;
  readonly onClose: () => void;
}) {
  const exiting = usePresenceExiting();
  const lifetime = useRef<AbortController | undefined>(undefined);
  useLayoutEffect(() => {
    if (exiting) return;
    const controller = createRequestCancellation();
    lifetime.current = controller;
    return () => controller.abort();
  }, [exiting, expectedSubject, record.id]);
  const [saved, setSaved] = useState(() => loadRecovery(record.id));
  const { snapshot, blocked: storageBlocked } = saved;
  const recovery = snapshot?.recovery;
  const [confirmed, setConfirmed] = useState(
    recovery?.confirmedDigest !== undefined &&
      record.review.needs.some(
        (need) =>
          need.type === 'trust_confirmation' && need.commands_digest === recovery.confirmedDigest,
      ),
  );
  const [connectionsReady, setConnectionsReady] = useState(false);
  const [connectionRevision, setConnectionRevision] = useState(0);
  const [failure, setFailure] = useState<Refusal | undefined>(
    storageBlocked
      ? { message: publicCopy.storageReadUnavailable }
      : recovery === undefined
        ? undefined
        : { message: credentialSetupMessage },
  );
  // Another message replaces a refusal together with the time it stated.
  const setError = (message?: string) =>
    setFailure(message === undefined ? undefined : { message });
  const waiting = useRetryCooldown(failure?.retryAt);
  const command = useRef<DraftStartCommand | undefined>(recovery?.command);
  const unresolved = useRef(recovery?.command !== undefined);
  const [uncertain, setUncertain] = useState(recovery?.command !== undefined);
  const [needsSignIn, setNeedsSignIn] = useState(recovery !== undefined);
  const [credentialOwner, setCredentialOwner] = useState(recovery?.owner ?? expectedSubject);
  const explicitRetryRequired = useRef(recovery !== undefined);
  const credentialReturnTo = routePath({ kind: 'public_trigger', publicId: record.public_id });
  const needs = [...record.review.needs].sort((a, b) => needOrder[a.type] - needOrder[b.type]);
  const trust = needs.find((need) => need.type === 'trust_confirmation');
  const ownerReview = needs.some((need) => need.type === 'owner_requires_review');
  const missing = needs.flatMap((need) => (need.type === 'connection' ? [need.service] : []));
  const connectionsOnly = missing.length > 0 && missing.length === needs.length;

  const retryRead = () => {
    const next = loadRecovery(record.id);
    setSaved(next);
    if (next.blocked) {
      setError(publicCopy.storageReadUnavailable);
      return;
    }
    command.current = next.snapshot?.recovery?.command;
    unresolved.current = command.current !== undefined;
    setUncertain(unresolved.current);
    setConfirmed(
      next.snapshot?.recovery?.confirmedDigest !== undefined &&
        next.snapshot?.recovery.confirmedDigest === trust?.commands_digest,
    );
    setCredentialOwner(next.snapshot?.recovery?.owner ?? expectedSubject);
    setNeedsSignIn(next.snapshot?.recovery !== undefined);
    explicitRetryRequired.current = true;
    setError(next.snapshot?.recovery === undefined ? undefined : credentialSetupMessage);
  };

  const start = async (): Promise<ActionOutcome> => {
    const controller = lifetime.current;
    const interrupted: ActionOutcome = { kind: 'rejected', message: publicCopy.retry };
    if (
      controller === undefined ||
      controller.signal.aborted ||
      exiting ||
      storageBlocked ||
      needsSignIn
    )
      return interrupted;
    const owner = recovery?.owner ?? credentialOwner ?? expectedSubject;
    if (owner === undefined || snapshot === undefined) {
      const message = 'Your CMA account could not be checked. Try again.';
      setError(message);
      return { kind: 'rejected', message };
    }
    explicitRetryRequired.current = false;
    command.current ??= {
      key: crypto.randomUUID(),
      body: {
        trust_confirmed_digest: confirmed ? trust?.commands_digest : undefined,
        acknowledgements: [],
      },
    };
    setError(undefined);
    let attempt: DraftRecoverySnapshot | undefined;
    let dispatched = false;
    try {
      attempt = replaceDraftRecovery(record.id, snapshot, {
        owner,
        confirmedDigest: command.current.body.trust_confirmed_digest,
        command: command.current,
      });
      setSaved({ snapshot: attempt, blocked: false });
      await checkCredentialRecoveryOwner(recovery?.owner, controller.signal);
      if (controller.signal.aborted) return interrupted;
      assertDraftRecovery(record.id, attempt);
      dispatched = true;
      const result = await client.requests.start(record.id, command.current.body, {
        idempotencyKey: command.current.key,
      });
      command.current = undefined;
      clearDraftRecovery(record.id, attempt);
      unresolved.current = false;
      setUncertain(false);
      onChanged(result);
      return { kind: 'succeeded', message: publicCopy.continue };
    } catch (cause) {
      if (!dispatched && controller.signal.aborted) return interrupted;
      if (cause instanceof DraftRecoveryChangedError) {
        setSaved((current) => ({ ...current, blocked: true }));
        explicitRetryRequired.current = true;
        setError(publicCopy.storageChanged);
        return { kind: 'rejected', message: publicCopy.storageChanged };
      }
      if (!dispatched && !(cause instanceof CredentialAccountError)) {
        explicitRetryRequired.current = true;
        setUncertain(true);
        setError(publicCopy.storageUnavailable);
        return { kind: 'unknown', message: publicCopy.storageUnavailable };
      }
      const credentialRefusal = needsSandboxCredentialSetup(cause);
      const unknown =
        !credentialRefusal && (!dispatched || unresolved.current || isUnsettledCommand(cause));
      unresolved.current = unknown;
      setUncertain(unknown);
      const required = credentialRefusal || cause instanceof CredentialAccountError;
      setNeedsSignIn(required);
      explicitRetryRequired.current = true;
      if (!unknown) command.current = undefined;
      const refused = refusal(cause);
      let { message } = refused;
      setFailure(refused);
      if (attempt !== undefined) {
        const retained: DraftCredentialRecovery = {
          owner,
          confirmedDigest:
            command.current === undefined
              ? confirmed
                ? trust?.commands_digest
                : undefined
              : command.current.body.trust_confirmed_digest,
          command: command.current,
        };
        try {
          const updated = replaceDraftRecovery(record.id, attempt, retained);
          setSaved({ snapshot: updated, blocked: false });
        } catch (storageError) {
          if (storageError instanceof DraftRecoveryChangedError) {
            setSaved((current) => ({ ...current, blocked: true }));
            setError(publicCopy.storageChanged);
            return { kind: 'unknown', message: publicCopy.storageChanged };
          }
          // The write-ahead packet remains recoverable if this update fails.
          command.current = attempt.recovery?.command;
          unresolved.current = command.current !== undefined;
          setUncertain(unresolved.current);
          message = publicCopy.storageUnavailable;
          setError(message);
        }
      }
      if (
        cause instanceof ApiError &&
        [
          'launch_requirements_not_met',
          'trust_confirmation_mismatch',
          'launch_not_startable',
          'launch_changed',
          'idempotency_recovery_required',
        ].includes(cause.code ?? '')
      ) {
        if (cause.code === 'launch_requirements_not_met') {
          setConnectionsReady(false);
          setConnectionRevision((value) => value + 1);
        }
        try {
          onChanged(await client.requests.read(record.id));
        } catch {
          /* Keep the last observed review when its refresh fails. */
        }
      }
      return { kind: unresolved.current ? 'unknown' : 'rejected', message };
    }
  };
  const startAction = useAsyncAction({
    availability: { allowed: true },
    execute: start,
    reconcile: start,
    pendingLabel: publicCopy.continue,
    unknownMessage: publicCopy.retry,
    reportUnexpectedError: (cause) => {
      explicitRetryRequired.current = true;
      setFailure(refusal(cause));
    },
  });
  const satisfy = () => {
    setConnectionsReady(true);
    if (!explicitRetryRequired.current && !ownerReview && (trust === undefined || confirmed))
      void startAction.run();
  };
  const canStart = connectionsReady && (trust === undefined || confirmed);
  const connectionTarget: ConnectionTarget = { type: 'launch', id: record.id };
  return (
    <Modal
      open
      title={connectionsOnly ? connectionCopy.required : publicCopy.review}
      onClose={onClose}
      dismissible={!startAction.busy}
      footer={
        <Button
          variant="primary"
          disabled={
            startAction.busy ||
            waiting ||
            (!storageBlocked && (needsSignIn || (!uncertain && !canStart)))
          }
          onClick={() => {
            if (storageBlocked) retryRead();
            else void (startAction.canReconcile ? startAction.reconcile() : startAction.run());
          }}
        >
          {storageBlocked || uncertain
            ? publicCopy.retry
            : connectionsOnly
              ? connectionCopy.verifyAll
              : publicCopy.continue}
        </Button>
      }
    >
      <div className="public-review">
        <ConnectionWizard
          key={`${record.id}:${connectionRevision}`}
          target={connectionTarget}
          onReady={satisfy}
          onCancel={onClose}
        />
        {needs.map((need, index) => {
          switch (need.type) {
            case 'trust_confirmation':
              return (
                <section key={index}>
                  <h3>{needNames[need.type]}</h3>
                  <SoftwareDetails disclosures={record.trust.disclosures} />
                  <label className="public-confirm">
                    <input
                      type="checkbox"
                      checked={confirmed}
                      disabled={startAction.busy || uncertain || storageBlocked}
                      onChange={(event) => setConfirmed(event.target.checked)}
                    />
                    {publicCopy.confirmation}
                  </label>
                </section>
              );
            case 'connection':
              return null;
            case 'owner_requires_review':
              return (
                <section key={index}>
                  <h3>{needNames[need.type]}</h3>
                  <p>{publicCopy.reviewDetails}</p>
                  {preview === undefined ? (
                    <SoftwareDetails disclosures={record.trust.disclosures} />
                  ) : (
                    <Details preview={preview} expanded />
                  )}
                </section>
              );
            case 'repeat_choice':
              return <p key={index}>{needNames[need.type]}</p>;
          }
        })}
        <Presence>
          {failure === undefined ? null : (
            <RefusalNotice
              className="public-error"
              message={failure.message}
              retryAt={failure.retryAt}
            />
          )}
        </Presence>
        {needsSignIn ? (
          <SandboxCredentialSetup
            returnTo={credentialReturnTo}
            expectedSubject={credentialOwner}
            onChecked={(subject) => {
              setCredentialOwner((original) => original ?? subject);
              setNeedsSignIn(false);
              setError(undefined);
            }}
          />
        ) : null}
      </div>
    </Modal>
  );
}
