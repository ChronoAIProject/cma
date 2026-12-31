import { FundingDispatchDenied } from '../../data/fundingDispatchDenied';
import type { AgentV2Session } from './client';
import { recoverV2Control } from './controls';
import { recoverV2Interruption } from './interruption';
import type { StopAction, StopOutcome } from './stopOutcome';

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
  action?: StopAction,
) {
  const requireFunding = () => {
    if (!canSpend()) throw new FundingDispatchDenied();
  };
  const control: StopOutcome =
    session.journal.readControl()?.commandId === null
      ? await recoverV2Control(session, signal, requireFunding, action)
      : { kind: 'over' };
  if (session.journal.interruption.read()?.receipt === null)
    await recoverV2Interruption(session, signal, requireFunding);
  const input =
    session.journal.read()?.state === 'pending'
      ? await session.recover(() => {}, signal, true, canSpend)
      : undefined;
  return { control, input };
}
