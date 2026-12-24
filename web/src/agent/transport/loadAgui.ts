import type { CmaWebClient } from '../../api/client';
import type { AgentEvent, AgentUsage } from '../../api/types';
import { mergeTranscriptSnapshot } from '../chronology';
import {
  conversationFromTranscript,
  foldAgentEvent,
  type ConversationState,
} from '../conversation';
import { transientReadFailure, type AgentLoadLineage, type ReadyAgent } from '../loadAgent';
import { readAgentProjections } from './projections';

function withUsage(conversation: ConversationState, usage: AgentUsage): ConversationState {
  return { ...conversation, usage };
}

/** The older protocol: the transcript first, then all recorded events page by page. */
export async function loadAguiAgent(
  client: CmaWebClient,
  agentId: string,
  signal: AbortSignal,
  allowIncompleteHistory = false,
  lineage?: AgentLoadLineage,
  onInputReady?: (ready: ReadyAgent) => void,
  onHistoryProgress?: (ready: ReadyAgent) => void,
): Promise<ReadyAgent & { readonly durableEvents: readonly AgentEvent[] }> {
  const {
    hierarchy,
    transcript,
    usage: usageRead,
  } = readAgentProjections(client, agentId, signal, lineage);
  const metadata = hierarchy.then((value) => {
    signal.throwIfAborted();
    onInputReady?.({
      ...value,
      conversation: conversationFromTranscript({ agentId, turns: [], throughSeq: 0 }),
      historyLoading: true,
    });
    return value;
  });
  const projections = Promise.all([metadata, transcript]).then(([value, transcript]) => {
    signal.throwIfAborted();
    const snapshot = conversationFromTranscript(transcript);
    onInputReady?.({
      ...value,
      conversation: snapshot,
      historyLoading: true,
      historyUnavailable: false,
      replayReady: true,
    });
    return { ...value, transcript, snapshot };
  });
  const [{ detail, workspace, transcript: persisted, snapshot }, usage] = await Promise.all([
    projections,
    usageRead,
  ]);
  signal.throwIfAborted();
  let conversation = conversationFromTranscript({ ...persisted, turns: [], throughSeq: 0 });
  const durableEvents: AgentEvent[] = [];
  let cursor = 0;
  let historyUnavailable = false;
  const preview = withUsage(snapshot, usage);
  let previewPublished = onInputReady !== undefined;
  for (;;) {
    let page;
    try {
      page = await client.readAgentEvents(agentId, { cursor, signal });
    } catch (error) {
      if (signal.aborted || !allowIncompleteHistory || !transientReadFailure(error)) throw error;
      historyUnavailable = true;
      break;
    }
    signal.throwIfAborted();
    durableEvents.push(...page.items);
    conversation = page.items.reduce(foldAgentEvent, conversation);
    if (page.next === undefined) break;
    if (page.next <= cursor) throw new Error('Agent event pagination did not advance.');
    cursor = page.next;
    // Publish the transcript once so older tool calls never appear newly active.
    if (!previewPublished) {
      onHistoryProgress?.({
        detail,
        workspace,
        conversation: preview,
        historyLoading: true,
        historyUnavailable: false,
      });
      previewPublished = true;
    }
  }
  conversation = historyUnavailable
    ? preview
    : mergeTranscriptSnapshot(conversation, snapshot, conversation.cursor, true);
  if (!historyUnavailable && usage.throughSeq >= (conversation.usage?.throughSeq ?? 0))
    conversation = withUsage(conversation, usage);

  return {
    detail,
    workspace,
    conversation,
    durableEvents,
    historyLoading: false,
    historyUnavailable,
    replayReady: true,
  };
}
