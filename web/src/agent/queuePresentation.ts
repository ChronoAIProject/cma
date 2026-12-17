import type { ConversationMessage, ConversationState } from './model';
import type { OptimisticMessage } from './optimisticMessages';
import type { QueuedInputsControl } from './transport/queuedInputsStatus';

export function recordedQueueInputs(
  messages: readonly ConversationMessage[],
  binding: ConversationState['responseBinding'],
) {
  const inputs = new Map<string, ConversationMessage[]>();
  for (const message of messages) {
    if (
      message.role !== 'user' ||
      message.status !== 'complete' ||
      message.liveOnly ||
      message.commandId === undefined
    )
      continue;
    const matches = inputs.get(message.commandId);
    if (matches) matches.push(message);
    else inputs.set(message.commandId, [message]);
  }
  return (commandId: string, responseId?: string) => {
    const matches = inputs.get(commandId);
    if (!matches) return;
    const exact = matches.find(
      (message) =>
        message.responseId !== undefined &&
        (responseId === undefined || message.responseId === responseId),
    );
    if (exact) return { kind: 'exact', message: exact } as const;
    const input = matches.length === 1 ? matches[0] : undefined;
    if (!input || input.responseId !== undefined) return;
    if (binding?.commandId === commandId && binding.turnSequence.toString() === input.runId) {
      if (responseId !== undefined && responseId !== binding.responseId) return;
      return { kind: 'bound', responseId: binding.responseId, message: input } as const;
    }
    return { kind: 'command-only', message: input } as const;
  };
}

/** Dispatch bookkeeping is not evidence that an idle Send waited behind another turn. */
export function queuePresentation(
  conversation: ConversationState,
  messages: readonly OptimisticMessage[],
  queue: QueuedInputsControl | undefined,
) {
  const command = (message: OptimisticMessage) =>
    message.receipt && 'commandId' in message.receipt ? message.receipt.commandId : undefined;
  const binding = conversation.responseBinding;
  const active = conversation.activeRunId === String(binding?.turnSequence) ? binding : undefined;
  const isActive = (item: { commandId: string; responseId: string }) =>
    item.commandId === active?.commandId && item.responseId === active.responseId;
  const delivered = new Map(
    conversation.messages
      .filter((message) => message.role === 'user')
      .map((message) => [message.commandId, message]),
  );
  const hasTurnResult = (commandId: string, responseId: string) => {
    const input = delivered.get(commandId);
    if (
      input?.responseId !== responseId ||
      input.liveOnly ||
      input.status !== 'complete' ||
      input.runId === undefined
    )
      return false;
    const result = conversation.turnOutcomes?.[input.runId];
    if (result === 'failed' || result === 'interrupted') return true;
    return (
      result === 'completed' &&
      conversation.messages.some(
        (reply) =>
          reply.runId === input.runId &&
          reply.role === 'assistant' &&
          reply.finalAnswer &&
          !reply.liveOnly &&
          reply.status === 'complete',
      )
    );
  };
  const rows = [...(queue?.items ?? [])];
  for (const outcome of queue?.outcomes ?? []) {
    if (outcome.kind !== 'waiting' || outcome.terminal || !outcome.revisionPending) continue;
    const edit = queue?.confirmedEdits?.get(outcome.commandId);
    if (edit?.responseId !== outcome.responseId) continue;
    if (rows.some((row) => row.commandId === outcome.commandId)) continue;
    rows.push({
      commandId: edit.commandId,
      responseId: edit.responseId,
      revision: edit.revision,
      input: edit.text,
      busy: true,
    });
  }
  const recovering = new Set(
    rows.filter((item) => item.needsRecovery).map((item) => item.commandId),
  );
  // A paired interrupt may briefly appear in queue discovery during handoff.
  // Its receipt identifies an immediate input even after the tab is reopened.
  const immediate = (message: OptimisticMessage) =>
    message.source === 'interrupt' || (message.queued === false && message.source === undefined);
  const direct = new Set(messages.filter(immediate).map(command));
  // Discovery may beat the Send receipt. Hold only newly discovered rows until
  // that request settles. Never correlate different inputs by their text.
  const pending = messages.find(
    (message) =>
      immediate(message) &&
      (message.state === 'sending' || message.state === 'unconfirmed') &&
      command(message) === undefined &&
      message.queueBeforeSend !== undefined,
  );
  const awaitingReceipt = pending?.state === 'sending' ? pending : undefined;
  const items = rows.filter(
    (item) =>
      item.needsRecovery ||
      ((awaitingReceipt === undefined ||
        awaitingReceipt.queueBeforeSend!.includes(item.commandId)) &&
        !direct.has(item.commandId) &&
        !isActive(item) &&
        !delivered.has(item.commandId)),
  );
  // Keep immediate sends visible until their user frame arrives. An omitted
  // queue entry still needs its own status refresh when its command is unknown.
  const accepted = new Map(
    messages
      .filter((message) => message.state === 'accepted')
      .map((message) => [command(message), message]),
  );
  const outcomes = (queue?.outcomes ?? []).filter(
    (outcome) =>
      !items.some((item) => item.commandId === outcome.commandId) &&
      !recovering.has(outcome.commandId) &&
      outcome.kind !== 'delivered' &&
      !(outcome.kind === 'failed' && hasTurnResult(outcome.commandId, outcome.responseId)) &&
      (outcome.kind === 'review' ||
        outcome.kind === 'uncertain' ||
        (outcome.terminal && outcome.kind !== 'completed') ||
        (!delivered.has(outcome.commandId) &&
          (!isActive(outcome) || outcome.input === undefined) &&
          !direct.has(outcome.commandId) &&
          (!accepted.has(outcome.commandId) ||
            (outcome.kind === 'unknown' &&
              outcome.input !== undefined &&
              accepted.get(outcome.commandId)?.queued === true)))),
  );
  const represented = new Set([...items, ...outcomes].map((entry) => entry.commandId));
  const unconfirmed = new Set<string>();
  for (const message of messages) {
    const receipt = message.receipt;
    if (!message.restored || !receipt || !('commandId' in receipt)) continue;
    const { commandId, responseId } = receipt;
    const observation = queue?.outcomes.find(
      (item) => item.commandId === commandId && item.responseId === responseId,
    );
    const started =
      message.executionObserved || isActive(receipt) || observation?.kind === 'running';
    if (started) continue;
    unconfirmed.add(message.id);
    if (
      queue?.observing &&
      ![...items, ...outcomes].some(
        (item) => item.commandId === commandId && item.responseId === responseId,
      ) &&
      !observation?.terminal &&
      delivered.get(commandId)?.responseId !== responseId
    ) {
      outcomes.push({
        commandId,
        responseId,
        input: message.content,
        kind: 'checking',
        terminal: false,
      });
    }
  }
  const visible = messages
    .filter((message) => {
      if (unconfirmed.has(message.id)) return false;
      const id = command(message);
      return id === undefined || (!represented.has(id) && !delivered.has(id));
    })
    .map((message) => {
      const receipt = message.receipt;
      if (!receipt || !('commandId' in receipt)) return message;
      const edit = queue?.confirmedEdits?.get(receipt.commandId);
      const content = edit?.responseId === receipt.responseId ? edit.text : message.content;
      const queued = isActive(receipt) || message.restored ? false : message.queued;
      return content === message.content && queued === message.queued
        ? message
        : { ...message, content, queued };
    });
  // A restored queue entry can start before its durable user-message frame arrives.
  const starting = [...rows, ...(queue?.outcomes ?? [])].find(
    (item) => isActive(item) && item.input !== undefined && !recovering.has(item.commandId),
  );
  if (
    starting &&
    !represented.has(starting.commandId) &&
    (pending === undefined || pending.queueBeforeSend!.includes(starting.commandId)) &&
    !delivered.has(starting.commandId) &&
    !visible.some((message) => command(message) === starting.commandId)
  )
    visible.push({
      id: `starting:${starting.commandId}`,
      content: starting.input!,
      state: 'accepted',
      queued: false,
      receipt: { commandId: starting.commandId, responseId: starting.responseId },
    });
  return { items, messages: visible, outcomes };
}
