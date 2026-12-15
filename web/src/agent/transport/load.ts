import { TransportError, type V2AgentEventItem, type V2AgentEventPage } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import type { AgentTranscript } from '../../api/types';
import { conversationFromTranscript } from '../conversation';
import { mergeTranscriptSnapshot } from '../chronology';
import { transientReadFailure, type AgentLoadLineage, type ReadyAgent } from '../loadAgent';
import type { ConversationState } from '../model';
import { sameApprovalProjection, withApprovalProjection } from './externalApprovalProjection';
import { foldV2Item } from './projection';
import type { AgentV2Session } from './client';
import { conversationFromHead } from './liveHead';
import { createIdentityHandoff, IDENTITY_HANDOFF_ENABLED } from './identityGate';
import { createProjectionPublication } from './publication';
import { readAgentProjections } from './projections';
import type { AuthorizedOpeningReads, takeOpeningReads } from './openingReads';
import { IdentityChangedError } from './identity';
import { ApprovalBaselineRequired } from './approvalBaseline';
import { OPENING_EVENT_PAGE_LIMIT } from './openingReplay';

export function readyOpeningPreview(
  prepared: AuthorizedOpeningReads | undefined,
  v2: AgentV2Session,
): ReadyAgent | undefined {
  if (!prepared?.replay?.isPending()) return;
  const hierarchy = prepared.reads.completedHierarchy();
  const transcript = prepared.reads.completedTranscript();
  if (!hierarchy || !transcript) return;
  return {
    ...hierarchy,
    v2,
    v2Items: [],
    conversation: conversationFromTranscript(transcript),
    historyLoading: true,
  };
}

export async function loadV2Agent(
  client: CmaWebClient,
  agentId: string,
  signal: AbortSignal,
  v2: AgentV2Session,
  allowIncomplete = false,
  onProgress?: (ready: ReadyAgent) => void,
  lineage?: AgentLoadLineage,
  onInputReady?: (ready: ReadyAgent) => void,
  onReadAuthorized?: () => void,
  opening?: Pick<NonNullable<ReturnType<typeof takeOpeningReads>>, 'read' | 'completed'>,
  publishedOpening?: ReadyAgent,
): Promise<ReadyAgent & { readonly durableEvents: readonly [] }> {
  const preparedAtEntry = opening?.completed();
  const previewAtEntry =
    onInputReady && !publishedOpening ? readyOpeningPreview(preparedAtEntry, v2) : undefined;
  const earlyPreview = publishedOpening ?? previewAtEntry;
  if (previewAtEntry) {
    // The preview already exists when this fresh account read starts.
    await v2.authorize(signal);
  } else if (!publishedOpening) {
    await v2.authorizeLoad(signal);
  }
  // The same fresh check can publish observed preparation and admit this batch.
  // This synchronous callback cannot supply or retain authorization itself.
  onReadAuthorized?.();
  signal.throwIfAborted();
  v2.journal.read();
  const prepared = preparedAtEntry ?? (await opening?.read());
  signal.throwIfAborted();
  prepared?.assertCurrent();
  if (prepared !== undefined && prepared.owner !== v2.owner) throw new IdentityChangedError();
  const publishInput = (
    metadata: Pick<ReadyAgent, 'detail' | 'workspace'>,
    preview: ConversationState,
  ) =>
    onInputReady?.({
      ...metadata,
      v2,
      v2Items: [],
      conversation: preview,
      historyLoading: true,
    });
  if (previewAtEntry) onInputReady?.(previewAtEntry);
  const reads = prepared?.reads ?? readAgentProjections(client, agentId, signal, lineage);
  const tolerateIncomplete = async <Value>(read: () => Promise<Value>) => {
    try {
      return await read();
    } catch (error) {
      if (signal.aborted || !allowIncomplete || !transientReadFailure(error)) throw error;
    }
  };
  let pageHandoff: (() => boolean) | undefined;
  const readPage = (pageCursor?: string) =>
    tolerateIncomplete(async () => {
      // Only the immediately preceding post-page proof can admit the next
      // page. Publication callbacks and expired handoffs require a fresh read.
      if (pageCursor !== undefined && !pageHandoff?.()) await v2.authorize(signal);
      pageHandoff = undefined;
      signal.throwIfAborted();
      v2.journal.read();
      return await v2.events.snapshot(agentId, {
        limit: OPENING_EVENT_PAGE_LIMIT,
        pageCursor,
        signal,
        externalApprovals: true,
        messageBindings: true,
        toolOutput: true,
        toolExitCodes: true,
        retainedOutput: true,
      });
    });
  // Input authority and the latest transcript do not depend on rich event pages.
  // Observe every parallel failure even if another read or early callback fails.
  // Projections that finish before metadata can share one publication check.
  // A later completion never joins a check that has already started.
  const hierarchy = reads.hierarchy;
  let completedFirstPage: V2AgentEventPage | undefined;
  let observedHead: ConversationState | undefined;
  let usageComplete = false;
  const usageRead = reads.usage.then((usage) => {
    usageComplete = true;
    return usage;
  });
  const preparedHistoryComplete = () => {
    const transcript = reads.completedTranscript();
    return (
      prepared?.replay !== undefined &&
      usageComplete &&
      transcript !== undefined &&
      completedFirstPage?.next_page_cursor === null &&
      observedHead?.agentIncarnation === completedFirstPage.incarnation &&
      Math.max(transcript.throughSeq, observedHead.cursor) <=
        Number(completedFirstPage.through_cursor.split('.').at(-1))
    );
  };
  const publish = createProjectionPublication(
    hierarchy,
    () => v2.authorize(signal),
    () => v2.journal.read(),
    signal,
    preparedHistoryComplete,
  );
  const blank = conversationFromTranscript({ agentId, turns: [], throughSeq: 0 });
  const publishPreview = (preview: ConversationState, skipIfComplete = true) =>
    publish((metadata) => {
      if (!skipIfComplete || !preparedHistoryComplete()) publishInput(metadata, preview);
    });
  const hierarchyPublished = onInputReady && !earlyPreview ? publishPreview(blank) : hierarchy;
  const publishTranscript = async (transcript: AgentTranscript | undefined) => {
    if (!transcript) return;
    const preview = conversationFromTranscript(transcript);
    if (onInputReady) await publishPreview(preview);
    return preview;
  };
  // A completed route read can join metadata's fresh publication check now.
  // Pending data still waits for completion and can only join a later batch.
  const completedTranscript = reads.completedTranscript();
  const transcriptPublished = earlyPreview
    ? Promise.resolve(earlyPreview.conversation)
    : completedTranscript === undefined
      ? tolerateIncomplete(() => reads.transcript).then(publishTranscript)
      : publishTranscript(completedTranscript);
  const projections = Promise.all([hierarchy, transcriptPublished]).then(([metadata, preview]) => ({
    ...metadata,
    preview,
  }));
  const firstPageRead = (prepared?.replay?.firstPage ?? readPage()).then(
    (page) => {
      completedFirstPage = page;
      return page;
    },
    (error: unknown) => {
      if (signal.aborted || !allowIncomplete || !transientReadFailure(error)) throw error;
      return undefined;
    },
  );
  const liveHead = tolerateIncomplete(async () => {
    if (onInputReady === undefined) return undefined;
    const head =
      prepared?.replay === undefined
        ? await v2.events.head(agentId, { signal, externalApprovals: true })
        : await prepared.replay.head;
    if (head === undefined) return undefined;
    const conversation = conversationFromHead(head);
    observedHead = conversation;
    // A matching one-page prefix can go straight to final publication only
    // once its transcript and usage are ready as well.
    await hierarchyPublished;
    const transcript = reads.completedTranscript();
    const waitingAtHead =
      completedFirstPage?.through_cursor === head.through_cursor &&
      (transcript === undefined ||
        (!usageComplete && transcript.throughSeq <= conversation.cursor)) &&
      (!completedFirstPage.externalApprovalProjection ||
        sameApprovalProjection(
          conversation.externalApprovalProjection,
          completedFirstPage.externalApprovalProjection,
        ));
    if (
      completedFirstPage === undefined ||
      completedFirstPage.next_page_cursor !== null ||
      conversation.cursor > Number(completedFirstPage.through_cursor.split('.').at(-1)) ||
      waitingAtHead
    )
      await publishPreview(conversation, false);
    return conversation;
  });
  const [{ detail, workspace, preview: latest }, usage, firstPage, head] = await Promise.all([
    projections,
    usageRead,
    firstPageRead,
    liveHead,
    hierarchyPublished,
  ]).finally(() => publish.dispose());
  // Preserve the final fresh check after every early publication callback.
  await v2.authorize(signal);
  pageHandoff = createIdentityHandoff(IDENTITY_HANDOFF_ENABLED);
  const preview = latest === undefined ? undefined : { ...latest, usage };
  let conversation: ConversationState = { ...blank, usage };
  const items: V2AgentEventItem[] = [];
  let incarnation: string | undefined;
  let page = firstPage;
  // The two projections are read concurrently. If the transcript observed a
  // later commit, take a new fixed event prefix before displaying it so live
  // replay can never move backwards from that preview. The SDK validates this
  // cursor's format and sequence; it remains opaque to the request machinery.
  if (
    page !== undefined &&
    Math.max(preview?.cursor ?? 0, head?.cursor ?? 0) >
      Number(page.through_cursor.split('.').at(-1))
  ) {
    page = await readPage();
    await v2.authorize(signal);
    pageHandoff = createIdentityHandoff(IDENTITY_HANDOFF_ENABLED);
    if (
      page !== undefined &&
      Math.max(preview?.cursor ?? 0, head?.cursor ?? 0) >
        Number(page.through_cursor.split('.').at(-1))
    ) {
      if (!allowIncomplete)
        throw new TransportError('Agent transcript is ahead of its available event history.');
      page = undefined;
    }
  }
  let previewPublished = onInputReady !== undefined && preview !== undefined;
  while (page !== undefined) {
    if (incarnation !== undefined && incarnation !== page.incarnation)
      throw new Error('Agent snapshot changed conversation identity.');
    incarnation = page.incarnation;
    if (head !== undefined && incarnation !== head.agentIncarnation)
      throw new Error('Agent snapshot changed conversation identity.');
    if (page.externalApprovalProjection) {
      if (
        [conversation, head].some(
          (prior) =>
            prior?.externalApprovalProjection &&
            !sameApprovalProjection(
              prior.externalApprovalProjection,
              page!.externalApprovalProjection!,
            ),
        )
      ) {
        v2.invalidateApprovalProjection();
        throw new ApprovalBaselineRequired('policy');
      }
      conversation = withApprovalProjection(conversation, page.externalApprovalProjection);
    }
    conversation = { ...conversation, agentIncarnation: incarnation };
    for (const item of page.items) conversation = foldV2Item(conversation, item);
    items.push(...page.items);
    const pageCursor = page.next_page_cursor ?? undefined;
    if (pageCursor === undefined) {
      conversation = { ...conversation, agentCursor: page.through_cursor };
      break;
    }
    // One complete transcript is the visible baseline. Historical event pages
    // rebuild tools and approvals offscreen; replaying each page in the view
    // briefly resurrects old turns and makes the conversation jump backwards.
    if (!previewPublished && preview !== undefined) {
      if (onProgress !== undefined) pageHandoff = undefined;
      onProgress?.({
        detail,
        workspace,
        conversation: preview,
        v2,
        v2Items: [],
        historyLoading: true,
      });
      previewPublished = true;
    }
    page = await readPage(pageCursor);
    await v2.authorize(signal);
    pageHandoff = createIdentityHandoff(IDENTITY_HANDOFF_ENABLED);
  }
  const complete = page !== undefined;
  const visible =
    preview === undefined
      ? complete
        ? conversation
        : { ...blank, usage }
      : complete
        ? mergeTranscriptSnapshot(conversation, preview, conversation.cursor, true)
        : preview;
  return {
    detail,
    workspace,
    conversation: visible,
    v2,
    v2Items: items,
    durableEvents: [],
    historyLoading: false,
    historyUnavailable: page === undefined,
  };
}
