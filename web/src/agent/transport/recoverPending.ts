import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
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

export async function recoverPendingV2Action(
  session: AgentV2Session,
  signal: AbortSignal,
  canSpend: () => boolean,
) {
  const requireFunding = () => {
    if (!canSpend()) throw new FundingDispatchDenied();
  };
  if (session.journal.readControl()?.commandId === null)
    await recoverV2Control(session, signal, requireFunding);
  if (session.journal.interruption.read()?.receipt === null)
    await recoverV2Interruption(session, signal, requireFunding);
  if (session.journal.read()?.state === 'pending')
    return session.recover(() => {}, signal, true, canSpend);
}
