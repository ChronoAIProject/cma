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
import type { AuthorizedOpeningReads } from './openingReads';
import { IdentityChangedError } from './identity';
import { ApprovalBaselineRequired } from './approvalBaseline';
import { OPENING_EVENT_PAGE_LIMIT } from './openingReplay';
import { retryUnavailable, serverRetryDelay } from './readRetry';
import { firstTaskTerminalObserved, type RecordedFirstTaskEvidence } from '../firstTaskEvidence';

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
  opening?: () => Promise<AuthorizedOpeningReads>,
): Promise<ReadyAgent & { readonly durableEvents: readonly [] }> {
  await retryUnavailable(signal, () => v2.authorizeLoad(signal));
  const authorize = () => retryUnavailable(signal, () => v2.authorize(signal));
  // The same fresh check can publish observed preparation and admit this batch.
  // This synchronous callback cannot supply or retain authorization itself.
  onReadAuthorized?.();
  signal.throwIfAborted();
  v2.journal.read();
  const prepared = opening === undefined ? undefined : await opening();
  const assertCurrent = () => {
    signal.throwIfAborted();
    prepared?.assertCurrent();
    v2.journal.read();
  };
  assertCurrent();
  if (prepared !== undefined && prepared.owner !== v2.owner) throw new IdentityChangedError();
  const reads =
    prepared?.reads ??
    readAgentProjections(client, agentId, signal, lineage, () => v2.authorize(signal));
  const tolerateIncomplete = async <Value>(read: () => Promise<Value>, allow = allowIncomplete) => {
    try {
      return await read();
    } catch (error) {
      if (
        signal.aborted ||
        !allow ||
        !transientReadFailure(error) ||
        serverRetryDelay(error) !== undefined
      )
        throw error;
    }
  };
  let pageHandoff: (() => boolean) | undefined;
  const readPage = (pageCursor?: string, firstPage?: Promise<V2AgentEventPage | undefined>) =>
    tolerateIncomplete(() =>
      retryUnavailable(signal, async (retry) => {
        if (!retry && firstPage !== undefined) return firstPage;
        // Only the immediately preceding post-page proof can admit the next
        // page. Publication callbacks and expired handoffs require a fresh read.
        if (retry || (pageCursor !== undefined && !pageHandoff?.())) await v2.authorize(signal);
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
      }),
    );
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
  // Metadata and the completed transcript are offered synchronously below.
  // A later head or final history always requires its own publication proof.
  let previewChecked =
    onInputReady && reads.completedTranscript() ? prepared?.previewChecked : undefined;
  const publish = createProjectionPublication(
    hierarchy,
    async () => {
      const checked = previewChecked?.(v2);
      previewChecked = undefined;
      if (!checked) await authorize();
    },
    assertCurrent,
    signal,
    preparedHistoryComplete,
  );
  const blank = conversationFromTranscript({ agentId, turns: [], throughSeq: 0 });
  let recordedFirstTask: RecordedFirstTaskEvidence | undefined;
  const emitPreview = (
    metadata: Pick<ReadyAgent, 'detail' | 'workspace'>,
    conversation: ConversationState,
  ) =>
    onInputReady?.({
      ...metadata,
      v2,
      v2Items: [],
      conversation,
      historyLoading: true,
      recordedFirstTask,
    });
  const publishPreview = (preview: ConversationState, skipIfComplete = true) =>
    publish((metadata) => {
      if (!skipIfComplete || !preparedHistoryComplete()) emitPreview(metadata, preview);
    });
  const hierarchyPublished = onInputReady ? publishPreview(blank) : hierarchy;
  let replayPreview: ConversationState | undefined;
  const publishTranscript = async (transcript: AgentTranscript | undefined) => {
    if (!transcript) return;
    const preview = conversationFromTranscript(transcript);
    if (onInputReady && (replayPreview === undefined || preview.cursor >= replayPreview.cursor))
      await publishPreview(preview);
    return preview;
  };
  // A completed route read can join metadata's fresh publication check now.
  // Pending data still waits for completion and can only join a later batch.
  const completedTranscript = reads.completedTranscript();
  const transcriptPreview =
    completedTranscript === undefined
      ? tolerateIncomplete(() => reads.transcript).then(publishTranscript)
      : publishTranscript(completedTranscript);
  let transcriptSettled = false;
  const transcriptPublished = transcriptPreview.then((preview) => {
    transcriptSettled = true;
    return preview;
  });
  const observeFirstPage = (page: V2AgentEventPage | undefined) => {
    completedFirstPage = page;
    return page;
  };
  const preparedPage = prepared?.replay?.firstPage;
  const firstPageRead =
    preparedPage === undefined
      ? readPage().then(observeFirstPage)
      : preparedPage.then(observeFirstPage, (error: unknown) =>
          readPage(undefined, Promise.reject(error)).then(observeFirstPage),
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
  }, true);
  const replay = async () => {
    const [{ detail, workspace }, firstPage, head, previewUsage] = await Promise.all([
      hierarchy,
      firstPageRead,
      liveHead,
      onInputReady === undefined ? usageRead : undefined,
      hierarchyPublished,
    ]);
    // Keep the authorization after any completed preview publication. A
    // transcript still in flight must not block the independently read pages.
    const earlyPreview =
      onInputReady === undefined || reads.completedTranscript() !== undefined
        ? await transcriptPublished
        : undefined;
    let finalReadAuthorized = false;
    const authorizePage = async () => {
      const projectionsSettled = transcriptSettled && usageComplete;
      await authorize();
      finalReadAuthorized = projectionsSettled;
      pageHandoff = createIdentityHandoff(IDENTITY_HANDOFF_ENABLED);
    };
    await authorizePage();
    let conversation = blank;
    const items: V2AgentEventItem[] = [];
    let incarnation: string | undefined;
    let page = firstPage;
    // The two projections are read concurrently. If the transcript observed a
    // later commit, take a new fixed event prefix before displaying it so live
    // replay can never move backwards from that preview. The SDK validates this
    // cursor's format and sequence; it remains opaque to the request machinery.
    if (
      page !== undefined &&
      Math.max(reads.completedTranscript()?.throughSeq ?? 0, head?.cursor ?? 0) >
        Number(page.through_cursor.split('.').at(-1))
    ) {
      page = await readPage();
      await authorizePage();
      if (
        page !== undefined &&
        Math.max(reads.completedTranscript()?.throughSeq ?? 0, head?.cursor ?? 0) >
          Number(page.through_cursor.split('.').at(-1))
      ) {
        if (!allowIncomplete)
          throw new TransportError('Agent transcript is ahead of its available event history.');
        page = undefined;
      }
    }
    let previewPublished = onInputReady !== undefined && earlyPreview !== undefined;
    const first = detail.firstMessage;
    const firstTaskNeedsHistory =
      onInputReady !== undefined &&
      (detail.status === 'ready' || detail.status === 'paused') &&
      first?.purpose === 'task' &&
      !['execution_observed', 'completed', 'failed'].includes(first.state);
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
      const confirmedWork =
        firstTaskNeedsHistory &&
        recordedFirstTask === undefined &&
        !firstTaskTerminalObserved(first, earlyPreview?.turnOutcomes) &&
        firstTaskTerminalObserved(first, conversation.turnOutcomes);
      if (confirmedWork) recordedFirstTask = { incarnation, first };
      const saved = conversation.messages;
      const publishSaved =
        onInputReady !== undefined &&
        saved.length > 0 &&
        (reads.completedTranscript()?.throughSeq ?? -1) < conversation.cursor &&
        (replayPreview?.messages !== saved || pageCursor === undefined);
      if (publishSaved)
        replayPreview = {
          ...blank,
          agentIncarnation: incarnation,
          cursor: conversation.cursor,
          messages: saved,
          ...(pageCursor === undefined && {
            latestTurnId: conversation.latestTurnId,
            turnOutcomes: conversation.turnOutcomes,
            turnTiming: conversation.turnTiming,
            recovery: conversation.recovery,
          }),
        };
      if (confirmedWork || publishSaved) {
        // This page has passed the post-read identity check. Publish only saved
        // text and separate work evidence, with no historical control cursor.
        assertCurrent();
        pageHandoff = undefined;
        emitPreview({ detail, workspace }, publishSaved ? replayPreview! : blank);
      }
      if (pageCursor === undefined) {
        conversation = { ...conversation, agentCursor: page.through_cursor };
        break;
      }
      // Legacy progress callers only receive the complete transcript projection.
      if (!previewPublished && earlyPreview !== undefined) {
        if (onProgress !== undefined) {
          assertCurrent();
          pageHandoff = undefined;
        }
        onProgress?.({
          detail,
          workspace,
          conversation: { ...earlyPreview, usage: previewUsage },
          v2,
          v2Items: [],
          historyLoading: true,
        });
        previewPublished = true;
      }
      page = await readPage(pageCursor);
      await authorizePage();
    }
    const complete = page !== undefined;
    return { detail, workspace, conversation, items, complete, finalReadAuthorized };
  };
  const loadHistory = async () => {
    const [{ detail, workspace, conversation, items, complete, finalReadAuthorized }, preview] =
      await Promise.all([replay(), transcriptPublished]);
    const caughtUp = complete && (preview === undefined || preview.cursor <= conversation.cursor);
    if (complete && !caughtUp && !allowIncomplete)
      throw new TransportError('Agent transcript is ahead of its available event history.');
    const visible =
      preview === undefined
        ? caughtUp
          ? conversation
          : (replayPreview ?? blank)
        : caughtUp
          ? mergeTranscriptSnapshot(conversation, preview, conversation.cursor, true)
          : preview;
    if (caughtUp && onInputReady !== undefined && !usageComplete)
      await publishPreview(visible, false);
    return { detail, workspace, visible, items, caughtUp, finalReadAuthorized };
  };
  const [history, usage] = await Promise.all([loadHistory(), usageRead]).finally(() =>
    publish.dispose(),
  );
  if (!history.finalReadAuthorized) await authorize();
  assertCurrent();
  return {
    detail: history.detail,
    workspace: history.workspace,
    conversation:
      usage.throughSeq >= (history.visible.usage?.throughSeq ?? 0)
        ? { ...history.visible, usage }
        : history.visible,
    v2,
    v2Items: history.items,
    durableEvents: [],
    historyLoading: false,
    historyUnavailable: !history.caughtUp,
    recordedFirstTask,
  };
}
