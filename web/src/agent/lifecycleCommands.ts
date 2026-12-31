import type { CmaWebClient } from '../api/client';
import type { useAgentActions } from './actions';
import type { AgentResourceState } from './controllerTypes';
import type { StopRequestOutcome } from './transport/stopOutcome';

export function sameStopResponse(
  displayed: AgentResourceState,
  current: AgentResourceState,
): boolean {
  if (
    displayed.status !== 'ready' ||
    current.status !== 'ready' ||
    displayed.v2 !== current.v2 ||
    displayed.detail.id !== current.detail.id ||
    displayed.conversation.activeRunId !== current.conversation.activeRunId
  )
    return false;
  const shown = displayed.conversation.responseBinding;
  const live = current.conversation.responseBinding;
  return (
    shown?.responseId === live?.responseId &&
    shown?.commandId === live?.commandId &&
    shown?.turnSequence === live?.turnSequence &&
    (shown === undefined || current.conversation.activeRunId === String(shown.turnSequence))
  );
}

export function lifecycleCommands(
  client: CmaWebClient,
  command: ReturnType<typeof useAgentActions>['command'],
) {
  const interrupt = (strict: boolean) =>
    command(
      'interrupt',
      (id, key, signal) => client.interruptAgent(id, { idempotencyKey: key, signal }),
      strict,
    );
  const run = async (...request: Parameters<typeof command>) => {
    await command(...request);
  };
  const restartAgent = client.restartAgent?.bind(client);
  return {
    interruptForControl: async (): Promise<StopRequestOutcome> => {
      const outcome = await interrupt(true);
      if (!outcome) throw new Error('The Agent could not be stopped. Please try again.');
      return outcome;
    },
    interrupt: async () => {
      await interrupt(false);
    },
    stop: () =>
      run('stop', (id, key, signal) => client.stopAgent(id, { idempotencyKey: key, signal })),
    restart:
      restartAgent &&
      (() =>
        run('restart', (id, key, signal) => restartAgent(id, { idempotencyKey: key, signal }))),
    delete: () =>
      run('delete', (id, key, signal) => client.deleteAgent(id, { idempotencyKey: key, signal })),
  };
}
