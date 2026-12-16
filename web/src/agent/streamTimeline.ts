import type { ConversationMessage, ConversationState, ToolCall } from './model';
import {
  groupToolCalls,
  type Entry,
  type OptimisticEntry,
  type TimelineEntry,
  type TimelineItem,
} from './timeline';
import type { OptimisticMessage } from './optimisticMessages';
import { isPendingTool, toolOutcome } from './toolStatus';

const entryCache = new WeakMap<Entry['item'], Entry>();
const emptyTail: readonly OptimisticMessage[] = [];

/** React identity follows a turn across its live and durable message ids. */
export function messageStreamKey(item: TimelineItem): string {
  if (item.kind === 'tools') return item.id;
  if (item.kind === 'optimistic') return optimisticStreamKey(item.item);
  if (item.kind === 'message') {
    const message = item.item;
    if (isOpeningInput(message)) return `input:${message.commandId}:${message.responseId}`;
    if (message.renderKey !== undefined) return `message:${message.renderKey}`;
  }
  return `${item.kind}:${item.item.id}`;
}

export function optimisticStreamKey(message: OptimisticMessage) {
  const { receipt } = message;
  return receipt && 'commandId' in receipt
    ? `input:${receipt.commandId}:${receipt.responseId}`
    : `local:${message.id}`;
}

function isOpeningInput(
  message: ConversationMessage,
): message is ConversationMessage & { commandId: string; responseId: string; runId: string } {
  return (
    message.role === 'user' &&
    message.commandId !== undefined &&
    message.responseId !== undefined &&
    message.runId !== undefined
  );
}

function bindOptimisticInputs(
  conversation: ConversationState,
  optimistic: readonly OptimisticMessage[],
) {
  const bound: OptimisticEntry[] = [];
  const tail: OptimisticMessage[] = [];
  for (const message of optimistic) {
    const { receipt } = message;
    const binding =
      receipt && 'commandId' in receipt
        ? (conversation.pendingResponseBindings?.get(receipt.commandId) ??
          conversation.responseBinding)
        : undefined;
    if (
      message.state === 'accepted' &&
      receipt &&
      'commandId' in receipt &&
      binding?.commandId === receipt.commandId &&
      binding.responseId === receipt.responseId
    )
      bound.push({ kind: 'optimistic', item: message, runId: String(binding.turnSequence) });
    else tail.push(message);
  }
  return { bound, tail };
}

function entry<Kind extends Entry['kind']>(
  kind: Kind,
  item: Extract<Entry, { kind: Kind }>['item'],
): Entry {
  const cached = entryCache.get(item);
  if (cached?.kind === kind) return cached;
  const value = { kind, item } as Entry;
  entryCache.set(item, value);
  return value;
}

function samePosition(previous: Entry, next: Entry) {
  return (
    previous.kind === next.kind &&
    previous.item.id === next.item.id &&
    previous.item.order === next.item.order &&
    previous.item.runId === next.item.runId &&
    (previous.kind !== 'message' ||
      next.kind !== 'message' ||
      (previous.item.role === next.item.role &&
        previous.item.liveOnly === next.item.liveOnly &&
        isOpeningInput(previous.item) === isOpeningInput(next.item)))
  );
}

function sameOptimisticPresentation(previous: OptimisticMessage, next: OptimisticMessage) {
  return (
    previous.id === next.id &&
    previous.content === next.content &&
    previous.at === next.at &&
    previous.state === next.state &&
    previous.queued === next.queued
  );
}

function placeOpeningInputs(
  entries: readonly Entry[],
  bound: readonly OptimisticEntry[],
): TimelineEntry[] {
  const ordered = [...entries].sort(
    (left, right) => (left.item.order ?? 0) - (right.item.order ?? 0),
  );
  const openings = new Map<string, TimelineEntry>(bound.map((entry) => [entry.runId, entry]));
  for (const entry of ordered)
    if (entry.kind === 'message' && isOpeningInput(entry.item))
      openings.set(entry.item.runId, entry);
  if (openings.size === 0) return ordered;
  const moved = new Set(openings.values());
  const pending = [...openings].map(([runId, entry]) => ({ turn: Number(runId), entry }));
  pending.sort((left, right) => left.turn - right.turn);
  const result: TimelineEntry[] = [];
  let next = 0;
  for (const entry of ordered) {
    const turn = Number(entry.item.runId);
    while (next < pending.length && pending[next]!.turn <= turn)
      result.push(pending[next++]!.entry);
    if (!moved.has(entry)) result.push(entry);
  }
  for (; next < pending.length; next++) result.push(pending[next]!.entry);
  return result;
}

function layout(entries: readonly Entry[], bound: readonly OptimisticEntry[]) {
  const ordered = placeOpeningInputs(entries, bound);
  const finalReply = new Map<string, string>();
  const continued = new Set<string>();
  let previousRole: 'user' | 'assistant' | undefined;
  for (const current of ordered) {
    if (current.kind === 'optimistic') previousRole = 'user';
    if (current.kind !== 'message') continue;
    const message = current.item;
    if (message.role === 'assistant' && message.runId !== undefined && !message.liveOnly)
      finalReply.set(message.runId, message.id);
    if (message.role === previousRole) continued.add(message.id);
    previousRole = message.role;
  }
  const items = groupToolCalls(ordered);
  const positions = new Map<string, number>();
  items.forEach((item, index) => {
    if (item.kind === 'tools')
      for (const tool of item.items) positions.set(`tool:${tool.id}`, index);
    else if (item.kind === 'optimistic') positions.set(messageStreamKey(item), index);
    else positions.set(`${item.kind}:${item.item.id}`, index);
  });
  return { items, positions, finalReply, continued, tail: emptyTail };
}

export function createStreamTimeline() {
  const liveCommands = new Map<string, { order: number | undefined; interacted: boolean }>();
  let previous:
    | {
        conversation: ConversationState;
        showLiveCommands: boolean;
        entries: readonly Entry[];
        bound: readonly OptimisticEntry[];
        projection: ReturnType<typeof layout>;
      }
    | undefined;
  const project = (
    conversation: ConversationState,
    showLiveCommands = false,
    optimistic: readonly OptimisticMessage[] = [],
  ) => {
    const before = previous?.conversation;
    const { bound, tail } = bindOptimisticInputs(conversation, optimistic);
    const boundMoved =
      previous?.bound.length !== bound.length ||
      bound.some((entry, index) => {
        const prior = previous?.bound[index];
        return (
          !prior ||
          prior.runId !== entry.runId ||
          messageStreamKey(prior) !== messageStreamKey(entry)
        );
      });
    const updatedBound = boundMoved
      ? []
      : bound.filter(
          (entry, index) => !sameOptimisticPresentation(previous!.bound[index]!.item, entry.item),
        );
    if (before?.agentIncarnation !== conversation.agentIncarnation) liveCommands.clear();
    const activeRunId = conversation.activeRunId;
    for (const tool of conversation.toolCalls) {
      if (
        showLiveCommands &&
        tool.kind === 'execute' &&
        toolOutcome(tool, activeRunId) === 'running' &&
        !liveCommands.has(tool.id)
      )
        liveCommands.set(tool.id, { order: tool.order, interacted: false });
    }
    const liveCommand = (tool: ToolCall) => {
      if (!showLiveCommands) return;
      const seen = liveCommands.get(tool.id);
      if (seen?.interacted || (activeRunId !== undefined && tool.runId === activeRunId))
        return seen;
    };
    if (
      before !== undefined &&
      before.agentIncarnation === conversation.agentIncarnation &&
      before.messages === conversation.messages &&
      before.toolCalls === conversation.toolCalls &&
      before.approvals === conversation.approvals &&
      before.plans === conversation.plans &&
      before.recovery === conversation.recovery &&
      before.activeRunId === conversation.activeRunId &&
      previous?.showLiveCommands === showLiveCommands &&
      !boundMoved &&
      updatedBound.length === 0
    )
      return tail.length === 0 ? previous!.projection : { ...previous!.projection, tail };
    const entries: Entry[] = [
      ...conversation.messages
        .filter(
          (item) =>
            !(
              item.liveOnly &&
              item.role === 'assistant' &&
              item.status === 'streaming' &&
              item.content === ''
            ),
        )
        .map((item) => entry('message', item)),
      ...conversation.toolCalls.flatMap((item) => {
        const command = liveCommand(item);
        if (command) return [entry('command', { ...item, order: command.order })];
        if (activeRunId !== undefined && item.runId === activeRunId && isPendingTool(item))
          return [];
        return [entry('tool', item)];
      }),
      ...conversation.approvals.map((item) => entry('approval', item)),
      ...conversation.plans
        .filter((item) => item.entries.length > 0 || item.incomplete)
        .map((item) => entry('plan', item)),
      ...conversation.recovery
        .filter((item) => item.clearsOn === undefined)
        .map((item) => entry('recovery', item)),
    ];
    let projection: ReturnType<typeof layout>;
    if (
      previous === undefined ||
      boundMoved ||
      previous.entries.length !== entries.length ||
      entries.some((item, index) => !samePosition(previous!.entries[index]!, item))
    ) {
      projection = layout(entries, bound);
    } else {
      projection = previous.projection;
      let items: TimelineItem[] | undefined;
      entries.forEach((item, index) => {
        if (item === previous!.entries[index]) return;
        items ??= [...projection.items];
        const position = projection.positions.get(`${item.kind}:${item.item.id}`)!;
        const current = items[position]!;
        if (current.kind === 'tools' && item.kind === 'tool') {
          const tools = current.items.map((tool) => (tool.id === item.item.id ? item.item : tool));
          items[position] = {
            ...current,
            items: tools,
            failed: tools.some((tool) => toolOutcome(tool, undefined) === 'failed'),
          };
        } else items[position] = item;
      });
      for (const item of updatedBound) {
        const position = projection.positions.get(messageStreamKey(item));
        if (position === undefined) continue;
        items ??= [...projection.items];
        items[position] = item;
      }
      if (items !== undefined) projection = { ...projection, items };
    }
    previous = { conversation, showLiveCommands, entries, bound, projection };
    return tail.length === 0 ? projection : { ...projection, tail };
  };
  return {
    project,
    keepLiveCommand(id: string) {
      const command = liveCommands.get(id);
      if (command) command.interacted = true;
    },
  };
}
