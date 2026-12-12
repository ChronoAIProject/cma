import type { CmaWebClient } from '../api/client';
import type { useAgentActions } from './actions';
import type { AgentResourceState } from './controllerTypes';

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
    shown?.turnSequence === live?.turnSequence &&
    (shown === undefined || current.conversation.activeRunId === String(shown.turnSequence))
  );
}

export function lifecycleCommands(
  client: CmaWebClient,
  command: ReturnType<typeof useAgentActions>['command'],
) {
  const interrupt = async (strict: boolean, currentResponse: boolean) => {
    if (!currentResponse) {
      if (strict) throw new Error('This response is no longer active.');
      return;
    }
    await command(
      'interrupt',
      (id, key, signal) => client.interruptAgent(id, { idempotencyKey: key, signal }),
      strict,
    );
  };
  const restartAgent = client.restartAgent?.bind(client);
  return {
    interrupt,
    stop: () =>
      command('stop', (id, key, signal) => client.stopAgent(id, { idempotencyKey: key, signal })),
    restart:
      restartAgent &&
      (() =>
        command('restart', (id, key, signal) => restartAgent(id, { idempotencyKey: key, signal }))),
    delete: () =>
      command('delete', (id, key, signal) =>
        client.deleteAgent(id, { idempotencyKey: key, signal }),
      ),
  };
}
