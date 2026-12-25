import type { CmaWebClient } from '../../api/client';
import { currentTransportUser } from '../../auth/retryMetadata';
import { foregroundAccount, type ReadRuntime } from '../../data/readRuntime';
import type { Change, Connection, History, LoadedPart, StreamFact } from '../live/connection';
import { RETURN_CHECK_MS } from '../live/limits';
import { unansweredStop } from '../live/savedStop';
import type { ReadyAgent } from '../loadAgent';
import { refreshConversation } from '../refreshConversation';
import { ApprovalBaselineRequired } from './approvalBaseline';
import type { AgentV2Session } from './client';
import { checkStop } from './controls';
import {
  noReviews,
  sameApprovalProjection,
  withApprovalProjection,
} from './externalApprovalProjection';
import { ConversationHydration } from './hydration';
import { loadV2Agent } from './load';
import { messageQueue } from './messageQueue';
import { discardOpeningReads, takeOpeningReads } from './openingReads';
import { readWithIdentity } from './privateRead';
import { readAgentDetails } from './projections';
import { noteTerminalProjection, terminalFrameTiming } from './terminalTiming';

/** The lookup of a saved Stop ends after this time. */
const STOP_CHECK_MS = 5000;

/** The rich events of the new protocol. The account is checked before and after every read. */
export function responsesConnection(
  client: CmaWebClient,
  runtime: ReadRuntime,
  session: AgentV2Session,
  prepared?: ReturnType<typeof takeOpeningReads>,
): Connection {
  const agentId = session.journal.agentId;
  const hydration = new ConversationHydration();
  let opening = prepared;
  let refusedReviews = 0;
  let streams = 0;
  let streamedAt: number | undefined;

  /** The page checks the account itself when its tab returns. The first stream joins that check. */
  const checkForStream = async (signal: AbortSignal) => {
    const { provider, after } = foregroundAccount(runtime);
    const returned = streamedAt !== undefined && streamedAt < after;
    streamedAt = Date.now();
    if (!provider || !returned) return session.authorize(signal);
    const freshAfter = Math.max(after, Date.now() - RETURN_CHECK_MS);
    const user = await currentTransportUser(provider, freshAfter)(signal);
    signal.throwIfAborted();
    session.assertOwner(user);
  };

  return {
    session,
    queue: messageQueue(session),
    commands: {
      async status(commandId, signal) {
        const command = await readWithIdentity(
          (attempt) => session.authorize(attempt),
          (attempt) => session.responses.readCommand(commandId, { signal: attempt }),
          signal,
        );
        await session.authorize(signal);
        signal.throwIfAborted();
        const { agent_id, response_id } = command.receipt;
        if (agent_id !== agentId || response_id !== null)
          throw new Error('The action receipt changed its conversation target.');
        return command;
      },
      async findStop(signal) {
        const control = unansweredStop(session.journal.saved);
        if (control)
          await checkStop(session, control, { signal, timeoutMs: STOP_CHECK_MS, automatic: true });
      },
    },
    async load({ signal, place, anew, arriving, onChecked }, show) {
      const lineage = place && { agentId, ...place };
      const reads =
        opening ??
        (arriving ? takeOpeningReads(client, agentId, signal, lineage, true) : undefined);
      opening = undefined;
      if (anew) hydration.reset();
      const refusedBefore = refusedReviews;
      const part = (
        ready: ReadyAgent & { readonly historyFailure?: unknown },
        history: History,
      ): LoadedPart => ({
        details: { detail: ready.detail, workspace: ready.workspace },
        history,
        failure: ready.historyFailure,
        items: ready.v2Items,
        change:
          history === 'loading' && isBlank(ready)
            ? undefined
            : (current, held) => {
                const next =
                  held === 'complete'
                    ? refreshConversation(current, { ...ready, durableEvents: [] })
                    : hydration.merge(ready.conversation, agentId, history === 'complete');
                // This answer is older than the refusal, so it cannot bring reviews back.
                return refusedReviews === refusedBefore
                  ? next
                  : withApprovalProjection(next, noReviews);
              },
      });
      try {
        const ready = await loadV2Agent(
          client,
          agentId,
          signal,
          session,
          anew,
          lineage,
          anew ? (partial) => show(part(partial, 'loading')) : undefined,
          onChecked,
          reads?.read,
        );
        show(part(ready, ready.historyUnavailable ? 'unavailable' : 'complete'));
      } finally {
        reads?.dispose();
      }
    },
    async readDetails(place, signal) {
      discardOpeningReads(client, agentId);
      await session.authorize(signal);
      const details = await readAgentDetails(client, agentId, place, signal);
      await session.authorize(signal);
      return details;
    },
    async readDetail(signal) {
      await session.authorize(signal);
      const detail = await client.readAgent(agentId, { signal });
      signal.throwIfAborted();
      return detail;
    },
    canFollow: ({ agentCursor }) => agentCursor !== undefined,
    async follow({ signal, from, once }, report) {
      await checkForStream(signal);
      const stream = ++streams;
      let confirm: ReturnType<typeof terminalFrameTiming>;
      await session.events.events(agentId, {
        signal,
        afterCursor: from.agentCursor,
        follow: once ? false : undefined,
        externalApprovals: true,
        messageBindings: true,
        toolOutput: true,
        toolExitCodes: true,
        retainedOutput: true,
        liveTimestamps: true,
        onExternalApprovalProjection(reviews) {
          signal.throwIfAborted();
          let refused = false;
          report({
            type: 'accepted',
            change(current) {
              const known = current.externalApprovalProjection;
              refused = known !== undefined && !sameApprovalProjection(known, reviews);
              return withApprovalProjection(current, refused ? noReviews : reviews);
            },
          });
          if (!refused) return;
          refusedReviews += 1;
          throw new ApprovalBaselineRequired('policy');
        },
        onEvent(frame) {
          signal.throwIfAborted();
          session.journal.requireCurrent();
          confirm = terminalFrameTiming(frame, stream);
          const change: Change = (current, held) => {
            const next = hydration.applyV2(current, frame, agentId, held !== 'complete');
            noteTerminalProjection(current, next, frame, signal);
            return next;
          };
          report({ type: 'event', change, about: newsOf(frame) });
        },
        onCursor(cursor) {
          confirm?.(cursor);
          confirm = undefined;
        },
      });
    },
  };
}

function isBlank({ conversation }: ReadyAgent) {
  return (
    conversation.agentCursor === undefined &&
    conversation.cursor === 0 &&
    conversation.messages.length === 0
  );
}

type Frame = Parameters<ConversationHydration['applyV2']>[1];

function newsOf(frame: Frame): Extract<StreamFact, { type: 'event' }>['about'] {
  if (frame.type !== 'cma.agent.event') return;
  const { kind, appended_at: at } = frame.data;
  if (kind?.type === 'conversation_available') return { news: 'prepared', at };
  if (
    kind?.type === 'status_changed' &&
    kind.from === 'paused' &&
    (kind.to === 'ready' || kind.to === 'working')
  )
    return { news: 'resumed', at };
}
