import type { CmaWebClient } from '../../api/client';
import type { AgentV2Session } from './client';
import { recoverV2Control } from './controls';
import { recoverV2Interruption } from './interruption';

export function pendingRecoveryKind(session: AgentV2Session | undefined): 'interrupt' | 'send' {
  const control = session?.journal.readControl();
  return session &&
    control?.commandId === null &&
    control.body.command.type === 'cancel' &&
    session.journal.read()?.state !== 'pending' &&
    session.journal.interruption.read()?.receipt !== null
    ? 'interrupt'
    : 'send';
}

async function recoverPendingV2Action(session: AgentV2Session, signal: AbortSignal) {
  if (session.journal.readControl()?.commandId === null) await recoverV2Control(session, signal);
  if (session.journal.interruption.read()?.receipt === null)
    await recoverV2Interruption(session, signal);
  if (session.journal.read()?.state === 'pending') return session.recover(() => {}, signal, true);
}

export async function pendingActionRecoveryIssue(
  session: AgentV2Session | undefined,
  legacy: ReturnType<NonNullable<CmaWebClient['agentTransport']>['legacySession']>,
  signal: AbortSignal,
) {
  if (session) {
    if ((await recoverPendingV2Action(session, signal)) === false)
      return 'The original message is still awaiting confirmation. Check the pending request again.';
  } else if (
    legacy?.journal.legacySuggestion.read()?.state === 'pending' &&
    !(await legacy.recoverLegacySuggestion(signal))
  ) {
    return 'The original suggestion is still awaiting confirmation.';
  }
}
