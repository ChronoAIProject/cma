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
import { stopRecoveryIsReadOnly } from './journal';
import { backgrounded, type StopObservation, type StopReceipt } from './stopObservation';
import { stopPresentation, useStopDeadline, type StopDelivery } from './stopPresentation';

type ControlEvidence =
  | { kind: 'identity-changed'; error: unknown }
  | { kind: 'command'; key: string; command: V2CommandStatus }
  | { kind: 'unavailable'; key?: string; transient?: boolean };

export type StopRequestState = 'stopping' | 'checking-request';

const failedDelivery = ({ status }: V2CommandStatus) =>
  status === 'failed' || status === 'cancelled';

function notice(command: V2CommandStatus, interruption: boolean): string | undefined {
  if (!failedDelivery(command)) return undefined;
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
  let pendingStopReadOnly = false;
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
        pendingStopReadOnly = stopRecoveryIsReadOnly(session.journal.readStopRecovery(control));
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
  const readRuntime = useReadRuntime();
  const authorityContext = useResourceAuthority();
  const overdue = useStopDeadline(observationKey);
  useEffect(() => {
    if (session === undefined || commandId === undefined || actionKey === undefined) return;
    let retry = 1000;
    let failures = 0;
    let recheckTerminalStop = false;
    let previous: string | undefined;
    let fastUntil: number | undefined;
    let earlyRead: { ordinaryAt: number; expiresAt: number } | undefined;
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
          if (recheckTerminalStop) observer.refresh('foreground');
        },
      },
      async (signal, publish, evidence) => {
        let key: string | undefined;
        try {
          const intent = retainedAction(session);
          if (intent?.commandId !== commandId || intent.key !== actionKey) return;
          key = intent.key;
          const target = intent.cancel ? { ...intent, journal: session.journal } : undefined;
          const active = target !== undefined && stop?.isCurrent(target);
          // A terminal Stop may still be visible until the turn ends. On focus
          // check the account without polling the command or the queue again.
          const terminalEvidence =
            intent.cancel &&
            evidence?.kind === 'command' &&
            evidence.key === key &&
            commandIsTerminal(evidence.command);
          if (recheckTerminalStop || terminalEvidence) {
            if (stop && !active) return;
            await session.authorizeForeground(readRuntime, authorityContext.epoch, signal);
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
          publish({ kind: 'command', key: intent.key, command });
          if (commandIsTerminal(command)) {
            recheckTerminalStop = Boolean(active || (intent.cancel && failedDelivery(command)));
            return recheckTerminalStop ? { cooldown: 0 } : undefined;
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
          signal.throwIfAborted();
          if (isIdentityChanged(error)) {
            publish({ kind: 'identity-changed', error });
            return;
          }
          const transient = transientReadFailure(error);
          publish({ kind: 'unavailable', key, transient });
          if (!transient) return;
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
            text: evidence.transient
              ? undefined
              : 'We couldn’t check this action. Reload the conversation to try again.',
          });
          return;
        }
        const { command } = evidence;
        if (command.turn_sequence !== null && command.turn_sequence !== intent.turnSequence) return;
        recheckTerminalStop =
          intent.cancel &&
          commandIsTerminal(command) &&
          (failedDelivery(command) ||
            stop?.isCurrent({ ...intent, journal: session.journal }) === true);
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
    pendingStopReadOnly,
    stopOwnsNotice: stopOwnsNotice && !result?.unavailable,
    presentation: receipt && { receipt, ...stopPresentation(delivery, overdue) },
  };
}
