import type { ToolCall } from './model';
import { isPendingTool } from './toolStatus';
import { durationLabel, toolDuration } from './workspaceTime';

export function toolTimingLabel(tool: ToolCall): string | undefined {
  if (isPendingTool(tool)) return undefined;
  const timing = toolDuration(tool.startedAt, tool.finishedAt);
  return timing && durationLabel(timing);
}

export function toolGroupTimingLabel(
  tools: readonly ToolCall[],
  screenInterval: boolean,
): string | undefined {
  if (tools.some(isPendingTool)) return undefined;
  const timings = tools
    .map((tool) => toolDuration(tool.startedAt, tool.finishedAt))
    .filter((timing) => timing !== undefined);
  const first = timings[0];
  if (first === undefined) return undefined;

  const ticksPerSecond = timings.reduce(
    (scale, timing) => (timing.ticksPerSecond > scale ? timing.ticksPerSecond : scale),
    first.ticksPerSecond,
  );
  let earliest = first.startTicks * (ticksPerSecond / first.ticksPerSecond);
  let latest = first.finishTicks * (ticksPerSecond / first.ticksPerSecond);
  let sum = 0n;
  let coarseIntervals = 0n;
  for (const timing of timings) {
    const multiplier = ticksPerSecond / timing.ticksPerSecond;
    const start = timing.startTicks * multiplier;
    const finish = timing.finishTicks * multiplier;
    if (start < earliest) earliest = start;
    if (finish > latest) latest = finish;
    sum += finish - start;
    if (timing.wholeSeconds) coarseIntervals += 1n;
  }

  if (screenInterval) {
    const ticks = latest - earliest;
    const wholeSeconds = coarseIntervals > 0n || (ticks > 0n && ticks % ticksPerSecond === 0n);
    return durationLabel({ ticks, ticksPerSecond, wholeSeconds });
  }
  if (coarseIntervals > 0n && timings.length > 1) {
    // The server truncates timestamps, so each whole-second interval can undercount by almost a second.
    const roundedUpSeconds = (sum + ticksPerSecond - 1n) / ticksPerSecond;
    return `<${roundedUpSeconds + coarseIntervals}s`;
  }
  return durationLabel({ ticks: sum, ticksPerSecond, wholeSeconds: coarseIntervals > 0n });
}
