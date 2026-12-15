import { subscribeToPageFocus } from '../data/pageFocus';
import { useEffect, useState } from 'react';
import type { ConversationState, ToolCall } from './model';
import { isPendingTool } from './toolStatus';
import { toolDuration } from './workspaceTime';

export const THINKING_NO_PROGRESS_THRESHOLD_MS = 5 * 60_000;

export function hasVisibleTurnProgress(state: ConversationState): boolean {
  const run = state.activeRunId;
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
  return JSON.stringify([
    state.messages
      .filter((item) => item.runId === runId && item.role === 'assistant')
      .map(({ content, status }) => [content, status]),
    state.reasoning.filter((item) => item.runId === runId).map(({ content }) => content),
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

export function recordedTurnActivity(state: ConversationState): RecordedTurnActivity {
  const runId = state.activeRunId;
  const messages = state.messages.filter(
    (item) => item.runId === runId && item.role === 'assistant' && item.content.trim() !== '',
  );
  const tools = state.toolCalls.filter((item) => item.runId === runId);
  const reasoning = state.reasoning.filter(
    (item) => item.runId === runId && item.content.trim() !== '',
  );
  const plans = state.plans.filter((item) => item.runId === runId && item.entries.length > 0);
  const pending = runId === undefined ? [] : tools.filter(isPendingTool);
  // A live gap drops later live text and reasoning of its turn until recorded
  // output arrives, so a frozen live-only reply or reasoning block is no phase.
  const liveGap = runId !== undefined && state.liveGapRuns?.has(runId) === true;
  const reply = messages.find(
    (message) => message.status === 'streaming' && !(liveGap && message.liveOnly),
  );
  const activeReasoning = liveGap
    ? undefined
    : reasoning.find((item) => item.status === 'streaming');
  const start = Date.parse(state.activeRunStartedAt ?? '');
  const lastAt = [
    ...messages.map(
      (item) => item.progressAt ?? (item.sequence === undefined ? undefined : item.at),
    ),
    ...tools.map((item) => item.progressAt ?? item.finishedAt ?? item.startedAt),
    ...reasoning.map((item) => item.progressAt),
    ...plans.map((item) => item.progressAt),
  ].reduce<string | undefined>((latest, candidate) => {
    const time = Date.parse(candidate ?? '');
    if (!Number.isFinite(time) || time < start) return latest;
    return latest === undefined || time > Date.parse(latest) ? candidate : latest;
  }, undefined);
  if (pending.length > 0)
    return {
      phase: 'Running a tool',
      starts: pendingToolStarts(pending, state.activeRunStartedAt),
      lastAt,
    };
  if (reply) return { phase: 'Responding', since: reply.at, lastAt };
  if (activeReasoning) return { phase: 'Reasoning', since: activeReasoning.startedAt, lastAt };
  return hasVisibleTurnProgress(state)
    ? { phase: 'Waiting for more activity', since: lastAt, lastAt }
    : { phase: 'Waiting for a response', since: state.activeRunStartedAt, lastAt };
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
