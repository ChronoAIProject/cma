import { useEffect, useRef, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import { useScheduledRead } from '../data/readScheduler';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { readStopRetryState, saveStopRetryState } from '../state/stopRetryDeadline';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import {
  AgentRequestCooldownNotice,
  agentRequestRetryAt,
  useAgentRequestCooldown,
} from './agentRequestCooldown';
import { STOP_RESPONSE_GUIDANCE } from './stopAgentCopy';
import './StopAgentDialog.css';

export function StopAgentDialog({
  client,
  agentId,
  requestKey,
  onChanged,
  onStopped,
  onClose,
}: {
  readonly client: CmaWebClient;
  readonly agentId: string;
  readonly requestKey: string;
  readonly onChanged: () => void;
  readonly onStopped: () => void;
  readonly onClose: () => void;
}) {
  const authority = useResourceAuthority();
  const viewer = authority.subject ?? undefined;
  const [confirmed, setConfirmed] = useState(false);
  const [accepted, setAccepted] = useState(false);
  const [sending, setSending] = useState(false);
  const [commandError, setCommandError] = useState<string>();
  const [retryState, setRetryState] = useState(() => readStopRetryState(viewer, agentId));
  const [attemptHadUncertainOutcome, setAttemptHadUncertainOutcome] = useState(false);
  const cooldown = useAgentRequestCooldown(retryState.retryAt);
  const [revision, setRevision] = useState(0);
  const identity = [
    authority.subject ?? null,
    authority.epoch,
    'manager',
    'agent',
    agentId,
    'stop-progress',
    resourceScopeId(client),
    requestKey,
  ] as const;
  const scope = JSON.stringify(identity);
  const [completedScope, setCompletedScope] = useState<string>();
  const complete = completedScope === scope;
  const command = useRef<Promise<void> | undefined>(undefined);
  const callbacks = useRef({ onChanged, onStopped });
  useEffect(() => {
    callbacks.current = { onChanged, onStopped };
  }, [onChanged, onStopped]);
  useEffect(() => {
    if (!confirmed) return;
    let active = true;
    command.current ??= client.stopAgent(agentId, { idempotencyKey: requestKey });
    void command.current
      .then(() => {
        if (!active) return;
        setAccepted(true);
        setRetryState({});
        saveStopRetryState(viewer, agentId, {});
        setCommandError(undefined);
        callbacks.current.onChanged();
      })
      .catch((cause: unknown) => {
        if (!active) return;
        const refusedUntil = agentRequestRetryAt(cause);
        const next = {
          retryAt: refusedUntil,
          uncertainKey:
            refusedUntil === undefined || attemptHadUncertainOutcome ? requestKey : undefined,
        };
        setRetryState(next);
        saveStopRetryState(viewer, agentId, next);
        if (refusedUntil === undefined)
          setCommandError(
            cause instanceof Error ? cause.message : 'The stop request could not be confirmed.',
          );
      })
      .finally(() => {
        if (active) setSending(false);
      });
    return () => {
      active = false;
    };
  }, [agentId, client, confirmed, requestKey, revision, viewer, attemptHadUncertainOutcome]);
  const { observation, refresh } = useScheduledRead({
    identity,
    resourceClass: 'operation',
    activity: 'pending',
    enabled: confirmed && !complete && authority.enabled,
    read: async (signal) => {
      const detail = await client.readAgent(agentId, { signal });
      if (detail.id !== agentId)
        throw new Error('Agent identity changed while checking stop progress.');
      return { value: detail.status };
    },
  });
  const status = observation.kind === 'ready' ? observation.result.value : undefined;
  if (!complete && status === 'stopped') setCompletedScope(scope);
  const announced = useRef<string>(undefined);
  useEffect(() => {
    if (!complete || announced.current === scope) return;
    announced.current = scope;
    callbacks.current.onStopped();
    callbacks.current.onChanged();
  }, [complete, scope]);
  const readError =
    observation.kind === 'error'
      ? 'We couldn’t confirm that the Agent stopped. Check its status again.'
      : status === 'failed' || status === 'deleted'
        ? 'The Agent is unavailable. Stopping has not been confirmed.'
        : undefined;
  const beginAttempt = () => {
    if (sending || (retryState.retryAt ?? 0) > Date.now()) return false;
    const next = {
      uncertainKey: retryState.uncertainKey === requestKey ? requestKey : undefined,
    };
    setAttemptHadUncertainOutcome(next.uncertainKey !== undefined);
    setRetryState(next);
    saveStopRetryState(viewer, agentId, next);
    setSending(true);
    return true;
  };
  if (!confirmed)
    return (
      <Modal
        open
        title="Stop Agent"
        onClose={onClose}
        footer={
          <>
            <Button onClick={onClose}>Cancel</Button>
            <Button
              variant="primary"
              disabled={cooldown?.waiting}
              onClick={() => {
                if (beginAttempt()) setConfirmed(true);
              }}
            >
              Stop Agent
            </Button>
          </>
        }
      >
        <p>
          Stopping this Agent ends its active work. Its conversation history and Worktree are
          retained. Delete remains a separate action.
        </p>
        {cooldown ? <AgentRequestCooldownNotice {...cooldown} /> : <p>{STOP_RESPONSE_GUIDANCE}</p>}
      </Modal>
    );
  return (
    <Modal
      open
      title={
        complete
          ? 'Agent stopped'
          : cooldown
            ? retryState.uncertainKey === requestKey
              ? 'Stop request unconfirmed'
              : 'Stop request refused'
            : 'Stopping Agent'
      }
      description={
        cooldown && !complete ? undefined : 'Progress follows the Agent’s confirmed state.'
      }
      dismissible={!sending}
      onClose={onClose}
      footer={
        <>
          <Button disabled={sending} onClick={onClose}>
            {complete ? 'Done' : 'Close'}
          </Button>
          {(commandError || cooldown) && !complete && !accepted ? (
            <Button
              disabled={sending || cooldown?.waiting}
              onClick={() => {
                if (!beginAttempt()) return;
                command.current = undefined;
                setCommandError(undefined);
                setRevision((value) => value + 1);
                refresh('user');
              }}
            >
              Retry stop request
            </Button>
          ) : null}
        </>
      }
    >
      {cooldown && !complete ? (
        <AgentRequestCooldownNotice {...cooldown} />
      ) : (
        <>
          <ol className="agent-stop-progress" aria-label="Stop Agent progress" aria-live="polite">
            <li>
              <span>Stop request</span>
              <strong>
                {accepted || complete ? 'Accepted' : commandError ? 'Unconfirmed' : 'In progress'}
              </strong>
            </li>
            <li>
              <span>Agent stopped</span>
              <strong>{complete ? 'Confirmed' : 'Waiting for confirmation'}</strong>
            </li>
          </ol>
          {complete ? (
            <p role="status">The Agent has stopped.</p>
          ) : (
            <p role="status">Waiting for the Agent to finish stopping.</p>
          )}
          {!complete && commandError ? <p role="alert">{commandError}</p> : null}
          {!complete && readError ? <p role="alert">{readError}</p> : null}
        </>
      )}
    </Modal>
  );
}
