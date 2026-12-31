import { isFocusAvailable } from '../ui/plate';
import { currentExternalApproval } from './externalApproval';
import type { ConversationState } from './model';

export function activityReview(conversation: ConversationState, selectedRunId?: string) {
  const currentRun = conversation.activeRunId ?? conversation.latestTurnId ?? selectedRunId;
  const approval =
    currentExternalApproval(conversation) ??
    conversation.approvals.find(
      (item) =>
        item.source !== 'external' &&
        item.runId === currentRun &&
        item.decision === undefined &&
        (currentRun === undefined || conversation.turnOutcomes?.[currentRun] === undefined),
    );
  if (approval)
    return { key: `approval:${approval.id}`, message: 'Approval needed', runId: approval.runId };

  const failedTurn = (runId: string | undefined) =>
    runId !== undefined && conversation.turnOutcomes?.[runId] === 'failed'
      ? conversation.recovery.find(
          (notice) =>
            notice.runId === runId &&
            notice.clearsOn === undefined &&
            notice.title === 'Agent run failed',
        )
      : undefined;
  const failure = failedTurn(currentRun) ?? failedTurn(selectedRunId);
  if (failure)
    return { key: `recovery:${failure.id}`, message: failure.title, runId: failure.runId };
}

export function visibleActivityTrigger(element: HTMLElement | null) {
  if (!element || !isFocusAvailable(element) || element.closest('[data-presence="exiting"]'))
    return null;
  const rect = element.getBoundingClientRect();
  const scroller = element.closest('.agent-surface__conversation')?.getBoundingClientRect();
  if (
    rect.top < Math.max(0, scroller?.top ?? 0) ||
    rect.bottom > Math.min(window.innerHeight, scroller?.bottom ?? window.innerHeight) ||
    rect.left < Math.max(0, scroller?.left ?? 0) ||
    rect.right > Math.min(window.innerWidth, scroller?.right ?? window.innerWidth)
  )
    return null;
  return element;
}

export function activityReturnFocus(
  triggerId: string,
  reviewId: string | undefined,
  fallback: () => HTMLElement | null,
) {
  const review = reviewId === undefined ? null : document.getElementById(reviewId);
  if (review) {
    review.scrollIntoView?.({ block: 'nearest' });
    return review;
  }
  return visibleActivityTrigger(document.getElementById(triggerId)) ?? fallback();
}
