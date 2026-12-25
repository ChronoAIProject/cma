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
import { backgrounded, type StopObservation } from './stopObservation';
import type { LiveAgent } from '../live/LiveAgent';
import { savedStops } from '../live/savedStop';
import { currentStop, type StopEvent } from '../live/stop';
import type { SavedCommands } from './journal';

type ControlEvidence =
  | { kind: 'identity-changed'; error: unknown }
  | { kind: 'command'; key: string; command: V2CommandStatus }
  | { kind: 'unavailable'; key?: string; transient?: boolean };

const failedDelivery = ({ status }: V2CommandStatus) =>
  status === 'failed' || status === 'cancelled';

type AcceptedAction = NonNullable<ReturnType<typeof acceptedAction>>;

/** The Stop state explains a Stop. This notice is for everything that has no state there. */
function notice(
  { interruption, cancel }: AcceptedAction,
  command: V2CommandStatus | undefined,
): string | undefined {
  if (command === undefined)
    return cancel
      ? undefined
      : 'We couldn’t check this action. Reload the conversation to try again.';
  if (!failedDelivery(command)) return undefined;
  if (interruption) return 'The current task could not be stopped. Your new message is saved.';
  return cancel ? undefined : 'The Agent couldn’t complete this action. Please try again.';
}

function stopDelivery(
  command: V2CommandStatus,
  { turnSequence }: AcceptedAction,
): Extract<StopEvent, { type: 'delivery' }>['result'] {
  if (failedDelivery(command)) return 'failed';
  return command.status === 'completed' &&
    command.turn_sequence === turnSequence &&
    (command.delivery === 'write_confirmed' || command.delivery === 'execution_observed')
    ? 'delivered'
    : 'pending';
}

/** The accepted action of the latest turn. Of two that stop that turn, the current Stop. */
function acceptedAction(records: SavedCommands | undefined, undelivered: readonly string[] = []) {
  const control = records?.readControl();
  const interruption = records?.interruption.read();
  const turn = Math.max(
    control?.commandId ? control.body.turn_sequence : 0,
    interruption?.receipt ? interruption.body.turn_sequence : 0,
  );
  const accepted = savedStops(records, { turn: String(turn) }).filter(
    ({ state }) => state === 'accepted',
  );
  if (interruption?.receipt && currentStop(accepted, undelivered)?.withMessage)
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

/**
 * Observe the retained receipt. GET retries never submit or retarget an action.
 * What happened to a Stop is reported; a notice is returned only for other actions.
 */
export function useControlStatus(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  onIdentityChange: (error: unknown) => boolean,
  stop?: StopObservation,
  live?: Pick<LiveAgent, 'report' | 'undelivered'>,
  /** Asks again each time it changes. */
  renewals = 0,
) {
  const [result, setResult] = useState<{
    session: AgentV2Session;
    id: string;
    key?: string;
    text?: string;
  }>();
  let action: ReturnType<typeof acceptedAction>;
  try {
    action = acceptedAction(session?.journal.saved, live?.undelivered);
  } catch {
    // Mutation and observation paths clear views whose local epoch has expired.
  }
  const commandId = action?.commandId;
  const actionKey = action?.key;
  const noticeMatchesView =
    !stop ||
    !action?.cancel ||
    (binding?.responseId === action.responseId && binding.turnSequence === action.turnSequence);
  const readRuntime = useReadRuntime();
  const authorityContext = useResourceAuthority();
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
          const intent = acceptedAction(session.journal, live?.undelivered);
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
          const current = acceptedAction(session.journal, live?.undelivered);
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
        const intent = acceptedAction(session.journal, live?.undelivered);
        if (
          intent?.commandId !== commandId ||
          intent.key !== actionKey ||
          evidence.key !== actionKey
        )
          return;
        const observed = (result: Extract<StopEvent, { type: 'delivery' }>['result']) => {
          const target = { turn: String(intent.turnSequence), responseId: intent.responseId };
          if (intent.cancel)
            live?.report({
              type: 'delivery',
              target,
              commandId,
              result,
              saved: savedStops(session.journal, target),
            });
        };
        if (evidence.kind === 'unavailable') {
          if (!evidence.transient) observed('unreadable');
          setResult({
            session,
            id: commandId,
            key: actionKey,
            text: evidence.transient ? undefined : notice(intent, undefined),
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
        observed(stopDelivery(command, intent));
        setResult({ session, id: commandId, key: actionKey, text: notice(intent, command) });
        if (
          intent.cancel &&
          command.status === 'completed' &&
          command.turn_sequence === intent.turnSequence
        )
          stop?.completed({ ...intent, journal: session.journal });
      },
    );
    return observer.dispose;
  }, [
    session,
    commandId,
    actionKey,
    onIdentityChange,
    live,
    stop,
    readRuntime,
    authorityContext.epoch,
    renewals,
  ]);
  return {
    notice:
      noticeMatchesView &&
      result?.session === session &&
      result?.id === commandId &&
      result?.key === actionKey
        ? result?.text
        : undefined,
  };
}
