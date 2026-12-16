import { subscribeToPageFocus } from '../data/pageFocus';
import { useEffect, useState } from 'react';
import type { ConversationState, LiveStreamProgress, ToolCall } from './model';
import { isPendingTool } from './toolStatus';
import { toolDuration } from './workspaceTime';

export const THINKING_NO_PROGRESS_THRESHOLD_MS = 5 * 60_000;

export function hasVisibleTurnProgress(state: ConversationState): boolean {
  const run = state.activeRunId;
  if (run === undefined) return false;
  return (
    state.messages.some(
      (item) => item.runId === run && item.role === 'assistant' && item.content.trim() !== '',
    ) ||
    state.reasoning.some((item) => item.runId === run && item.content.trim() !== '') ||
    state.toolCalls.some((item) => item.runId === run) ||
    state.plans.some((item) => item.runId === run && item.entries.length > 0)
  );
}

/** Only visible work changes restart the local observation window, never reconnects. */
export function thinkingProgressKey(state: ConversationState): string {
  const runId = state.activeRunId;
  const visibleText = (items: readonly { runId?: string; content: string }[]) =>
    items
      .filter((item) => item.runId === runId)
      .map((item) => item.content.trim())
      .filter(Boolean);
  return JSON.stringify([
    visibleText(state.messages.filter((item) => item.role === 'assistant')),
    visibleText(state.reasoning),
    state.toolCalls
      .filter((item) => item.runId === runId)
      .map(({ id, title, status, detail, output }) => [id, title, status, detail, output]),
    state.plans.filter((item) => item.runId === runId).map(({ entries }) => entries),
  ]);
}

export type TurnPhase =
  | 'Running a tool'
  | 'Responding'
  | 'Reasoning'
  | 'Waiting for more activity'
  | 'Waiting for a response';

type ToolStarts = { readonly oldest: string; readonly newest: string };

type RecordedTurnActivity =
  | { phase: 'Running a tool'; starts: ToolStarts | undefined; lastAt?: string }
  | { phase: Exclude<TurnPhase, 'Running a tool'>; since?: string; lastAt?: string };

function pendingToolStarts(
  tools: readonly ToolCall[],
  runStartedAt?: string,
): ToolStarts | undefined {
  const lowerBound = toolDuration(runStartedAt, runStartedAt) ? runStartedAt : undefined;
  let oldest: string | undefined;
  let newest: string | undefined;
  for (const { startedAt } of tools) {
    if (startedAt === undefined || !toolDuration(lowerBound ?? startedAt, startedAt)) return;
    if (oldest === undefined || toolDuration(startedAt, oldest)) oldest = startedAt;
    if (newest === undefined || toolDuration(newest, startedAt)) newest = startedAt;
  }
  return oldest !== undefined && newest !== undefined ? { oldest, newest } : undefined;
}

export function recordedTurnActivity(
  state: ConversationState,
  now = Date.now(),
): RecordedTurnActivity {
  const runId = state.activeRunId;
  if (runId === undefined) return { phase: 'Waiting for a response' };
  const messages = state.messages.filter(
    (item) => item.runId === runId && item.role === 'assistant' && item.content.trim() !== '',
  );
  const tools = state.toolCalls.filter((item) => item.runId === runId);
  const reasoning = state.reasoning.filter(
    (item) => item.runId === runId && item.content.trim() !== '',
  );
  const plans = state.plans.filter((item) => item.runId === runId && item.entries.length > 0);
  const pending = tools.filter(isPendingTool);
  // A live gap drops later live text and reasoning of its turn until recorded
  // output arrives, so a frozen live-only reply or reasoning block is no phase.
  const liveGap = state.liveGapRuns?.has(runId) === true;
  const start = Date.parse(state.activeRunStartedAt ?? '');
  const validTime = (value?: string) => {
    const time = Date.parse(value ?? '');
    return Number.isFinite(time) && time >= start && time <= now ? value : undefined;
  };
  const settlements = tools
    .filter((tool) => !isPendingTool(tool))
    .map((tool) => ({
      sequence: tool.sequence,
      at: validTime(tool.finishedAt) ?? validTime(tool.settledAt),
    }));
  const followsSettlements = (progress: LiveStreamProgress | undefined, at?: string) =>
    settlements.every((settlement) => {
      if (progress?.afterSequence !== undefined && settlement.sequence !== undefined)
        return progress.afterSequence >= settlement.sequence;
      return (
        at !== undefined &&
        settlement.at !== undefined &&
        Date.parse(at) > Date.parse(settlement.at)
      );
    });
  const streamTime = (item: { liveProgress?: LiveStreamProgress; progressAt?: string }) =>
    validTime(item.liveProgress === undefined ? item.progressAt : item.liveProgress.observedAt);
  const recordedStreamTime = (item: { liveProgress?: LiveStreamProgress; progressAt?: string }) => {
    const at = streamTime(item);
    return followsSettlements(item.liveProgress, at) ? at : undefined;
  };
  const lastAt = latestTime([
    ...messages.map((item) =>
      item.liveProgress !== undefined || item.status === 'streaming'
        ? recordedStreamTime(item)
        : (validTime(item.progressAt) ??
          (item.sequence === undefined ? undefined : validTime(item.at))),
    ),
    ...tools.flatMap((item) => [
      validTime(item.progressAt),
      validTime(item.finishedAt),
      validTime(item.startedAt),
    ]),
    ...reasoning.map(recordedStreamTime),
    ...plans.map((item) => validTime(item.progressAt)),
  ]);
  if (pending.length > 0)
    return {
      phase: 'Running a tool',
      starts: pendingToolStarts(pending, state.activeRunStartedAt),
      lastAt,
    };

  const streams = [
    ...messages
      .filter((item) => item.status === 'streaming' && !(liveGap && item.liveOnly))
      .map((item) => ({ item, phase: 'Responding' as const })),
    ...(liveGap
      ? []
      : reasoning
          .filter((item) => item.status === 'streaming')
          .map((item) => ({ item, phase: 'Reasoning' as const }))),
  ]
    .map(({ item, phase }) => ({ phase, progress: item.liveProgress, at: streamTime(item) }))
    .filter(({ progress, at }) => followsSettlements(progress, at))
    .sort((left, right) => {
      const rightAnchor = right.progress?.afterSequence;
      const leftAnchor = left.progress?.afterSequence;
      if (rightAnchor !== undefined && leftAnchor !== undefined && rightAnchor !== leftAnchor)
        return rightAnchor - leftAnchor;
      if (left.progress && right.progress) return right.progress.received - left.progress.received;
      return Date.parse(right.at ?? '') - Date.parse(left.at ?? '');
    });
  const latest = streams[0];
  if (latest) {
    if (latest.at === undefined) {
      if (settlements.length === 0) return { phase: latest.phase, lastAt };
    } else {
      const expiresAt = Date.parse(latest.at) + THINKING_NO_PROGRESS_THRESHOLD_MS;
      if (now < expiresAt) return { phase: latest.phase, since: latest.at, lastAt };
      return {
        phase: 'Waiting for more activity',
        since: new Date(expiresAt).toISOString(),
        lastAt,
      };
    }
  }
  if (!hasVisibleTurnProgress(state))
    return { phase: 'Waiting for a response', since: validTime(state.activeRunStartedAt), lastAt };
  const since =
    latest === undefined && settlements.every(({ at }) => at !== undefined)
      ? (latestTime(settlements.map(({ at }) => at)) ?? lastAt)
      : undefined;
  return { phase: 'Waiting for more activity', since, lastAt };
}

function latestTime(values: (string | undefined)[]) {
  return values.reduce<string | undefined>(
    (latest, candidate) =>
      candidate !== undefined &&
      (latest === undefined || Date.parse(candidate) > Date.parse(latest))
        ? candidate
        : latest,
    undefined,
  );
}

/** Sample elapsed time throughout the turn and restart the silence window on visible work. */
export function useTurnClock(progress: string | undefined) {
  const [now, setNow] = useState(Date.now);
  const [observation, setObservation] = useState({ progress, age: 0 });
  const active = progress !== undefined;

  useEffect(() => {
    if (!active) return;
    const update = () => setNow(Date.now());
    const timer = window.setInterval(update, 1000);
    const unsubscribe = subscribeToPageFocus(update);
    return () => {
      window.clearInterval(timer);
      unsubscribe();
    };
  }, [active]);

  useEffect(() => {
    if (progress === undefined) return;
    const observedAt = Date.now();
    const update = () => {
      setObservation({ progress, age: Math.max(0, Date.now() - observedAt) });
    };
    const timer = window.setInterval(update, 60_000);
    const threshold = window.setTimeout(update, THINKING_NO_PROGRESS_THRESHOLD_MS);
    const unsubscribe = subscribeToPageFocus(update);
    return () => {
      window.clearInterval(timer);
      window.clearTimeout(threshold);
      unsubscribe();
    };
  }, [progress]);

  return { now, observationAge: observation.progress === progress ? observation.age : 0 };
}
