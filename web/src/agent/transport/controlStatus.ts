import { isIdentityChanged } from './identity';
import { rateLimitDelay } from './readRetry';
import { useEffect, useState } from 'react';
import { commandIsTerminal, type V2CommandStatus } from '@cma/client';
import type { AgentV2Session } from './client';
import { transientReadFailure } from '../loadAgent';
import { watchRecovery, useReadRuntime } from '../../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../../data/resourceQuery';
import type { ConversationState } from '../model';
import { readWithIdentity } from './privateRead';
import { backgrounded, type StopObservation, type StopReceipt } from './stopObservation';
import { stopPresentation, useStopDeadline, type StopDelivery } from './stopPresentation';

type ControlEvidence =
  | { kind: 'identity-changed'; error: unknown }
  | { kind: 'command'; key: string; command: V2CommandStatus }
  | { kind: 'unavailable'; key?: string };

export type StopRequestState = 'stopping' | 'checking-request';

const failedDelivery = ({ status }: V2CommandStatus) =>
  status === 'failed' || status === 'cancelled';

function notice(command: V2CommandStatus, interruption: boolean): string | undefined {
  // Successful delivery is reflected by the conversation; keep only actionable status.
  if (command.status === 'completed') return undefined;
  if (interruption) {
    return failedDelivery(command)
      ? 'The current turn could not be stopped. Your new message is saved; check the conversation before retrying.'
      : 'Stopping the current turn…';
  }
  if (failedDelivery(command))
    return 'Your response action could not be delivered. Review the conversation before requesting another action.';
  return command.status === 'queued'
    ? 'Your response action is queued.'
    : 'Your response action is being delivered.';
}

function retainedAction(session: AgentV2Session | undefined) {
  const control = session?.journal.readControl();
  const interruption = session?.journal.interruption.read();
  // A later turn's Stop/approval supersedes an older interruption receipt. Two
  // cancellation requests for the same turn share the same runtime outcome.
  if (
    interruption?.receipt &&
    (!control?.commandId || interruption.body.turn_sequence >= control.body.turn_sequence)
  )
    return {
      commandId: interruption.receipt.controlId,
      key: interruption.key,
      responseId: interruption.responseId,
      turnSequence: interruption.body.turn_sequence,
      interruption: true,
      cancel: false,
    };
  return control?.commandId
    ? {
        commandId: control.commandId,
        key: control.key,
        responseId: control.responseId,
        turnSequence: control.body.turn_sequence,
        interruption: false,
        cancel: control.body.command.type === 'cancel',
      }
    : undefined;
}

/** Observe the retained receipt; GET retries never submit or retarget an action. */
export function useControlStatus(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  onIdentityChange: (error: unknown) => boolean,
  stop?: StopObservation,
) {
  const [result, setResult] = useState<{
    session: AgentV2Session;
    id: string;
    key?: string;
    text?: string;
    failed?: boolean;
    delivered?: boolean;
    unavailable?: boolean;
  }>();
  let commandId: string | undefined;
  let actionKey: string | undefined;
  let stopRequest: StopRequestState | undefined;
  let pendingStopKey: string | undefined;
  let receipt: StopReceipt | undefined;
  let observationKey: string | undefined;
  let delivery: StopDelivery = 'pending';
  let noticeMatchesView = true;
  let stopOwnsNotice = false;
  try {
    const action = retainedAction(session);
    commandId = action?.commandId;
    actionKey = action?.key;
    if (stop && action?.cancel) {
      noticeMatchesView =
        binding?.responseId === action.responseId && binding.turnSequence === action.turnSequence;
    }
    const control = session?.journal.readControl();
    if (
      session &&
      binding &&
      control?.body.command.type === 'cancel' &&
      control.responseId === binding.responseId &&
      control.body.turn_sequence === binding.turnSequence
    ) {
      if (control.commandId === null) {
        stopRequest = 'checking-request';
        pendingStopKey = control.key;
      } else {
        stopOwnsNotice = action?.cancel === true && action.key === control.key;
        receipt = {
          journal: session.journal,
          commandId: control.commandId,
          responseId: binding.responseId,
          turnSequence: binding.turnSequence,
        };
        observationKey = JSON.stringify([
          session.owner,
          session.journal.agentId,
          control.key,
          control.commandId,
          binding.responseId,
          binding.turnSequence,
        ]);
        if (
          result?.session === session &&
          result.id === control.commandId &&
          result.key === control.key
        ) {
          if (result.failed) delivery = 'failed';
          else if (result.delivered) delivery = 'confirmed';
        }
        if (delivery !== 'failed') stopRequest = 'stopping';
      }
    }
  } catch {
    // Mutation and observation paths clear views whose local epoch has expired.
  }
  const readRuntime = useReadRuntime();
  const authorityContext = useResourceAuthority();
  const overdue = useStopDeadline(observationKey);
  useEffect(() => {
    if (session === undefined || commandId === undefined || actionKey === undefined) return;
    let retry = 1000;
    let failures = 0;
    let previous: string | undefined;
    let fastUntil: number | undefined;
    let earlyRead: { ordinaryAt: number; expiresAt: number } | undefined;
    let started = false;
    let recheckFailedStop = false;
    const observer: ReturnType<typeof watchRecovery> = watchRecovery<ControlEvidence>(
      readRuntime,
      {
        identity: [
          session.owner,
          authorityContext.epoch,
          'responses',
          'agent',
          session.journal.agentId,
          'control-status',
          commandId,
          actionKey,
          resourceScopeId(session.responses),
        ],
        onHidden: () => {
          fastUntil = undefined;
          if (earlyRead) earlyRead = { ...earlyRead, expiresAt: 0 };
          if (recheckFailedStop) observer.refresh('foreground');
        },
      },
      async (signal, publish, evidence) => {
        let key: string | undefined;
        try {
          const intent = retainedAction(session);
          if (intent?.commandId !== commandId) return;
          key = intent.key;
          if (
            intent.cancel &&
            evidence?.kind === 'command' &&
            evidence.key === key &&
            failedDelivery(evidence.command)
          ) {
            await session.authorizeForeground(readRuntime, authorityContext.epoch, signal);
            return { cooldown: 0 };
          }
          const target = intent.cancel ? { ...intent, journal: session.journal } : undefined;
          const active = target !== undefined && stop?.isCurrent(target);
          if (!started) {
            started = true;
            if (target) fastUntil = stop?.reserveFast(target, Date.now());
          }
          const fastAttempt = earlyRead;
          if (fastAttempt !== undefined) {
            // A stale fast timer still owes the ordinary wait if its target changed.
            const now = Date.now();
            const delay = fastAttempt.ordinaryAt - now;
            const expired = now > fastAttempt.expiresAt;
            earlyRead = undefined;
            if (delay > 0 && (!active || expired)) return { next: delay, cooldown: delay };
          }
          const command = await readWithIdentity(
            (attempt) => session.authorize(attempt),
            (attempt) => session.responses.readCommand(commandId, { signal: attempt }),
            signal,
          );
          await session.authorize(signal);
          signal.throwIfAborted();
          const current = retainedAction(session);
          if (
            current?.commandId !== commandId ||
            current.key !== intent.key ||
            current.responseId !== intent.responseId ||
            current.turnSequence !== intent.turnSequence ||
            current.interruption !== intent.interruption ||
            current.cancel !== intent.cancel
          )
            return;
          if (active && target && !stop?.isCurrent(target)) return;
          if (
            command.receipt.command_id !== commandId ||
            command.receipt.agent_id !== session.journal.agentId ||
            command.receipt.response_id !== null ||
            (command.turn_sequence !== null && command.turn_sequence !== intent.turnSequence)
          )
            throw new Error('The action receipt changed its conversation target.');
          publish({ kind: 'command', key: intent.key, command });
          // The retained failed Stop needs foreground authority without another receipt read.
          if (commandIsTerminal(command))
            return intent.cancel && failedDelivery(command) ? { cooldown: 0 } : undefined;
          failures = 0;
          // An extra probe leaves the ordinary deadline and progress baseline intact.
          const remaining = fastAttempt ? fastAttempt.ordinaryAt - Date.now() : 0;
          if (remaining > 0) return { next: remaining, cooldown: remaining };
          const progress = JSON.stringify([
            command.status,
            command.delivery,
            command.observed_cursor,
            command.turn_sequence,
          ]);
          retry = previous === progress ? Math.min(retry * 2, 10000) : 1000;
          previous = progress;
          const expiresAt = fastUntil;
          fastUntil = undefined;
          const now = Date.now();
          if (
            expiresAt !== undefined &&
            now + 250 <= expiresAt &&
            !backgrounded() &&
            target &&
            stop?.isCurrent(target)
          ) {
            earlyRead = { ordinaryAt: now + retry, expiresAt };
            return { next: 250, cooldown: retry };
          }
          return { next: retry, cooldown: retry };
        } catch (error) {
          fastUntil = undefined;
          signal.throwIfAborted();
          if (isIdentityChanged(error)) {
            publish({ kind: 'identity-changed', error });
            return;
          }
          publish({ kind: 'unavailable', key });
          if (!transientReadFailure(error)) return;
          previous = undefined;
          retry = Math.min(retry * 2, 10000);
          const next = rateLimitDelay(error, retry, ++failures);
          return { next, cooldown: next, failed: true };
        }
      },
      (evidence) => {
        if (evidence.kind === 'identity-changed') {
          setResult(undefined);
          onIdentityChange(evidence.error);
          return;
        }
        const intent = retainedAction(session);
        if (
          intent?.commandId !== commandId ||
          intent.key !== actionKey ||
          evidence.key !== actionKey
        )
          return;
        if (evidence.kind === 'unavailable') {
          setResult({
            session,
            id: commandId,
            key: actionKey,
            unavailable: true,
            text: 'Your last request is saved, but its status is unavailable. Check its status again.',
          });
          return;
        }
        const { command } = evidence;
        if (command.turn_sequence !== null && command.turn_sequence !== intent.turnSequence) return;
        recheckFailedStop = intent.cancel && failedDelivery(command);
        setResult({
          session,
          id: commandId,
          key: actionKey,
          text: notice(command, intent.interruption),
          failed: failedDelivery(command),
          delivered:
            command.status === 'completed' &&
            command.turn_sequence === intent.turnSequence &&
            (command.delivery === 'write_confirmed' || command.delivery === 'execution_observed'),
        });
        if (
          intent.cancel &&
          command.status === 'completed' &&
          command.turn_sequence === intent.turnSequence
        )
          stop?.completed({ ...intent, journal: session.journal });
      },
    );
    return observer.dispose;
  }, [session, commandId, actionKey, onIdentityChange, stop, readRuntime, authorityContext.epoch]);
  return {
    notice:
      noticeMatchesView &&
      result?.session === session &&
      result?.id === commandId &&
      result?.key === actionKey
        ? result?.text
        : undefined,
    stopRequest,
    pendingStopKey,
    stopOwnsNotice: stopOwnsNotice && !result?.unavailable,
    presentation: receipt && { receipt, ...stopPresentation(delivery, overdue) },
  };
}
