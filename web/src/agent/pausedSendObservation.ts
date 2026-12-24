import type { SandboxDetail } from '../api/types';
import { currentSandboxReadVersion } from '../data/resourceAccess';
import type { PendingReadActivity, ReadResult } from '../data/readScheduler';
import type { LiveAgent } from './live';

type StartedCommand = { readonly commandId: string };
type PausedSendAttempt = {
  readonly settle: () => void;
  readonly identify: (command: StartedCommand) => void;
};
export type PausedSendDispatch = () => PausedSendAttempt | undefined;

/** Follows the message that is on its way now until the server has it or certainly has not. */
export function followPausedSend(
  attempt: PausedSendAttempt,
  { snapshot, subscribe }: Pick<LiveAgent, 'snapshot' | 'subscribe'>,
  signal: AbortSignal,
) {
  const { messages } = snapshot().input;
  const sent = messages.find(({ delivery }) => delivery.phase === 'sending')?.id;
  const stop = subscribe(() => {
    const delivery = snapshot().input.messages.find(({ id }) => id === sent)?.delivery;
    if (delivery && ['sending', 'checking', 'unconfirmed'].includes(delivery.phase)) return;
    stop();
    if (delivery?.phase === 'accepted') attempt.identify(delivery);
    else attempt.settle();
  });
  signal.addEventListener('abort', stop);
}

export function createPausedSendObservation<Scope extends object>(scope: Scope) {
  let active = false;
  let current:
    (PendingReadActivity & { readonly after: number; command?: StartedCommand }) | undefined;
  let terminal: StartedCommand | undefined;
  function settleTerminal() {
    if (current?.command && terminal?.commandId === current.command.commandId) current = undefined;
  }
  return {
    scope,
    activate() {
      active = true;
      return () => {
        active = false;
        current = undefined;
      };
    },
    activity() {
      if (current && performance.now() < current.expiresAt) return current;
    },
    dispatch(wake: () => void) {
      if (!active) return;
      const attempt: NonNullable<typeof current> = {
        after: currentSandboxReadVersion(),
        expiresAt: performance.now() + 30_000,
      };
      current = attempt;
      wake();
      return {
        settle: () => {
          if (current === attempt) current = undefined;
        },
        identify: (command: StartedCommand) => {
          if (current !== attempt) return;
          attempt.command = command;
          settleTerminal();
        },
      };
    },
    observe(sample: ReadResult<SandboxDetail>) {
      if (current && (sample.readVersion ?? 0) > current.after && sample.value.status !== 'paused')
        current = undefined;
    },
    observeTerminal(command: StartedCommand | undefined) {
      terminal = command;
      settleTerminal();
    },
  };
}
