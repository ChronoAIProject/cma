import type { AnswerContext } from '@cma/client';
import type { AgentController, MessageAcceptance } from './controllerTypes';
import type { SteeringMode } from './SteeringMode';
import type { AgentV2Session } from './transport/client';
import type { useOptimisticMessages } from './optimisticMessages';
import { hasConfirmedCompletion } from './queuePresentation';
import type { useAgentConnectionReadiness } from './connectionReadiness';
import type { useConnectionGate } from '../connections/useConnectionGate';
import type { ConnectionReport } from '../connections/client';

export function messageSubmission({
  controller,
  beforeSend,
  optimistic,
  connection,
  connections,
  agentId,
  viewerId,
  readOnly,
  steeringMode,
  v2,
}: {
  readonly controller: AgentController;
  readonly beforeSend?: (() => Promise<boolean>) | null;
  readonly optimistic: ReturnType<typeof useOptimisticMessages>;
  readonly connection: ReturnType<typeof useAgentConnectionReadiness>;
  readonly connections: ReturnType<typeof useConnectionGate>;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly readOnly: boolean;
  readonly steeringMode: SteeringMode | 'send';
  readonly v2?: AgentV2Session;
}) {
  return async (
    content: string,
    onAccepted: (receipt?: MessageAcceptance) => void,
    answerContext?: AnswerContext,
    onRefused?: (reason?: 'answer_changed' | 'suggestions_unavailable') => void,
    freshConnections?: ConnectionReport,
  ) => {
    const verified = freshConnections ?? connection.verified;
    if (readOnly || verified === undefined) return;
    const queue = controller.queuedInputs;
    const queueBeforeSend = queue && [
      ...queue.items.map((item) => item.commandId),
      ...queue.outcomes.filter(hasConfirmedCompletion).map((item) => item.commandId),
    ];
    const message = optimistic.begin(
      content,
      steeringMode === 'send' ? undefined : steeringMode,
      queueBeforeSend,
    );
    // Show the local draft immediately. Only a confirmed selection may reach
    // the input journal or the network.
    if (beforeSend && !(await beforeSend())) {
      message.discard();
      onRefused?.();
      return;
    }
    return new Promise<void>((resolve) => {
      const settled = () => {
        message.settled();
        resolve();
      };
      const cancelled = (reason?: 'answer_changed' | 'suggestions_unavailable') => {
        message.cancelled();
        onRefused?.(reason);
        resolve();
      };
      const send = () => {
        const submit =
          steeringMode === 'interrupt' ? controller.interruptWithMessage : controller.send;
        if (submit === undefined) {
          cancelled();
          return;
        }
        const args: Parameters<AgentController['send']> = [
          content,
          (receipt) => {
            if (message.accepted(receipt)) onAccepted(receipt);
            resolve();
          },
          message.observed,
          cancelled,
          answerContext,
        ];
        const request =
          steeringMode === 'interrupt'
            ? controller.interruptWithMessage!(
                args[0],
                args[1],
                args[2],
                args[3],
                message.ordinaryInput,
              )
            : answerContext === undefined
              ? controller.send(args[0], args[1], args[2], args[3])
              : controller.send(...args);
        void request.then(settled, settled);
      };
      if (
        v2?.owner === (viewerId ?? verified.owner) &&
        controller.resourceAvailability.state === 'live'
      ) {
        send();
      } else {
        void connections.checkAndRun(
          { type: 'agent', id: agentId },
          viewerId ?? verified.owner,
          send,
          v2 !== undefined && controller.resourceAvailability.state === 'live'
            ? connection.takePrepared
            : undefined,
          cancelled,
        );
      }
    });
  };
}
