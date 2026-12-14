import { ApiError } from '@cma/client';
import type { AgentV2Session } from './client';
import type { QueuedCancellationRecord } from './queuedJournal';

export async function recoverQueuedCancellation(
  session: AgentV2Session,
  intent: QueuedCancellationRecord,
  signal: AbortSignal,
) {
  let result;
  try {
    result = await session.responses.cancelQueuedResponse(
      session.journal.agentId,
      intent.responseId,
      intent.body,
      { idempotencyKey: intent.key, signal },
    );
  } catch (error) {
    // A conflict can hide a successful commit even on the first browser call.
    if (
      error instanceof ApiError &&
      ((error.status === 409 && error.code === 'queued_response_cancellation_not_admitted') ||
        (error.status === 422 && error.code === 'invalid_queued_cancellation_request'))
    ) {
      await session.authorize(signal);
      session.journal.queuedCancellation.refused(intent.key);
    }
    throw error;
  }
  await session.authorize(signal);
  session.journal.queuedCancellation.accepted(intent.key, result.cancellation.receipt.command_id);
  return result.response;
}
