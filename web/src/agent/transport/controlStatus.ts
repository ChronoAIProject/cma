import { rateLimitDelay } from './readRetry';
import { useEffect, useState } from 'react';
import { commandIsTerminal, type V2CommandStatus } from '@cma/client';
import type { AgentV2Session } from './client';
import { transientReadFailure } from '../loadAgent';
import { observeRead } from './readObserver';
import type { ConversationState } from '../model';
import { readWithIdentity } from './privateRead';
import { backgrounded, type StopObservation, type StopReceipt } from './stopObservation';
import { stopPresentation, useStopDeadline, type StopDelivery } from './stopPresentation';

export type StopRequestState = 'stopping' | 'checking-request';

function notice(command: V2CommandStatus, interruption: boolean): string | undefined {
  if (command.status !== 'failed' && command.status !== 'cancelled') return undefined;
  return interruption
    ? 'The current task could not be stopped. Your new message is saved.'
    : 'The Agent couldn’t complete this action. Please try again.';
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
      cancel: true,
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
      if (
        action.interruption &&
        noticeMatchesView &&
        !(
          result?.session === session &&
          result?.id === commandId &&
          result?.key === actionKey &&
          result?.failed
        )
      )
        stopRequest = 'stopping';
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
        stopOwnsNotice =
          action?.cancel === true && !action.interruption && action.key === control.key;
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
  const overdue = useStopDeadline(observationKey);
  useEffect(() => {
    if (session === undefined || commandId === undefined) return;
    let retry = 1000;
    let failures = 0;
    let terminalStop = false;
    let previous: string | undefined;
    let fastUntil: number | undefined;
    let earlyRead: { ordinaryAt: number; expiresAt: number } | undefined;
    const observer = observeRead(
      async (signal) => {
        let key: string | undefined;
        try {
          const intent = retainedAction(session);
          if (intent?.commandId !== commandId) return;
          key = intent.key;
          const target = intent.cancel ? { ...intent, journal: session.journal } : undefined;
          const active = target !== undefined && stop?.isCurrent(target);
          // A terminal Stop may still be visible until the turn ends. On focus
          // check the account without polling the command or the queue again.
          if (terminalStop) {
            if (!active) return;
            await session.authorize(signal);
            return { cooldown: 0 };
          }
          if (target && stop?.admitted(target) && !intent.interruption)
            fastUntil = Date.now() + 3000;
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
          setResult({
            session,
            id: commandId,
            key: intent.key,
            text: notice(command, intent.interruption),
            failed: command.status === 'failed' || command.status === 'cancelled',
            delivered:
              command.status === 'completed' &&
              command.turn_sequence === intent.turnSequence &&
              (command.delivery === 'write_confirmed' || command.delivery === 'execution_observed'),
          });
          if (
            command.status === 'completed' &&
            target &&
            command.turn_sequence === target.turnSequence
          )
            stop?.completed(target);
          if (commandIsTerminal(command)) {
            if (!active) return;
            terminalStop = true;
            return { cooldown: 0 };
          }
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
          if (signal.aborted || onIdentityChange(error)) return;
          const transient = transientReadFailure(error);
          setResult({
            session,
            id: commandId,
            key,
            unavailable: true,
            text: transient
              ? undefined
              : 'We couldn’t check this action. Reload the conversation to try again.',
          });
          if (!transient) return;
          previous = undefined;
          retry = Math.min(retry * 2, 10000);
          const next = rateLimitDelay(error, retry, ++failures);
          return { next, cooldown: next, failed: true };
        }
      },
      {
        onHidden: () => {
          fastUntil = undefined;
        },
      },
    );
    return () => observer.dispose();
  }, [session, commandId, onIdentityChange, stop]);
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
