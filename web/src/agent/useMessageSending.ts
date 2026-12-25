import type { useConnectionGate } from '../connections/useConnectionGate';
import type { MessagePress } from './ComposerProps';
import type { useAgentConnectionReadiness } from './connectionReadiness';
import type { AgentController } from './controllerTypes';
import { composer, type MessageRequest, type StopTarget } from './live';
import { usePreparedPress, type Preparation } from './usePreparedPress';

/** What the owner sends, from the message box or as a suggested answer. */
interface OwnerMessage {
  readonly text: string;
  readonly press: MessagePress;
  readonly request?: MessageRequest;
  /** The response that the message interrupts. */
  readonly interrupts?: StopTarget;
  readonly accepted?: (commandId: string) => void;
}

/** Applies the settings and checks the accounts first, so that the Agent works with both. */
export function useMessageSending({
  controller,
  beforeSend,
  connection,
  connections,
  agentId,
  viewerId,
  readOnly,
}: {
  readonly controller: AgentController;
  readonly beforeSend: Preparation | null;
  readonly connection: Pick<
    ReturnType<typeof useAgentConnectionReadiness>,
    'verified' | 'takePrepared'
  >;
  readonly connections: Pick<ReturnType<typeof useConnectionGate>, 'checkAndRun' | 'cancelFor'>;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly readOnly: boolean;
}) {
  const { messages, resourceAvailability, state } = controller;
  const { preparing, waiting, press } = usePreparedPress(
    !readOnly && composer(controller.input).canSend,
  );
  const v2 = state.status === 'ready' ? state.v2 : undefined;
  /** Tells whether the message was taken. */
  const send = async ({ text, press: pressed, request, interrupts, accepted }: OwnerMessage) => {
    const verified = pressed.verified ?? connection.verified;
    if (readOnly || !verified) return false;
    const owner = viewerId ?? verified.owner;
    const live = resourceAvailability.state === 'live';
    let wanted = request;
    const connect = (ended: AbortSignal) =>
      new Promise<boolean>((resolve) => {
        const target = { type: 'agent', id: agentId } as const;
        ended.addEventListener('abort', () => connections.cancelFor(target), { once: true });
        void connections.checkAndRun(
          target,
          owner,
          () => resolve(true),
          v2 && live ? connection.takePrepared : undefined,
          () => resolve(false),
          {},
        );
      });
    const interrupt = async (target: StopTarget) => {
      wanted = await messages.interruption(target);
      return wanted !== undefined;
    };
    return press(
      [
        ...(beforeSend ? [beforeSend] : []),
        ...(v2?.owner === owner && live ? [] : [connect]),
        ...(interrupts ? [() => interrupt(interrupts)] : []),
      ],
      () => {
        if (!messages.send(text, wanted, accepted)) return false;
        pressed.saved();
        return true;
      },
      pressed,
    );
  };
  return { preparing, waiting, send };
}
