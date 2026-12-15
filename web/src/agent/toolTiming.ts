import type { ToolCall } from './model';
import { isPendingTool } from './toolStatus';
import { durationLabel, toolDuration } from './workspaceTime';

const hasFraction = (value?: string) =>
  /T\d{2}:\d{2}:\d{2}\.\d+(?:Z|[+-]\d{2}:\d{2})$/.test(value ?? '');
function recordedTiming(tool: ToolCall) {
  const { startedAt, finishedAt } = tool;
  if (startedAt === undefined || finishedAt === undefined) return undefined;
  const milliseconds = toolDuration(startedAt, finishedAt);
  if (milliseconds === undefined) return undefined;
  const start = Date.parse(startedAt);
  return {
    start,
    finish: start + milliseconds,
    milliseconds,
    wholeSeconds: !hasFraction(startedAt) || !hasFraction(finishedAt),
  };
}

export function toolTimingLabel(tool: ToolCall): string | undefined {
  if (isPendingTool(tool)) return undefined;
  const timing = recordedTiming(tool);
  return timing && durationLabel(timing.milliseconds, timing.wholeSeconds);
}

export function toolGroupTimingLabel(
  tools: readonly ToolCall[],
  screenInterval: boolean,
): string | undefined {
  if (tools.some(isPendingTool)) return undefined;
  const timings = tools.map(recordedTiming).filter((timing) => timing !== undefined);
  const first = timings[0];
  if (first === undefined) return undefined;
  const milliseconds = screenInterval
    ? timings.reduce((end, timing) => Math.max(end, timing.finish), first.finish) -
      timings.reduce((start, timing) => Math.min(start, timing.start), first.start)
    : timings.reduce((sum, timing) => sum + timing.milliseconds, 0);
  const wholeSeconds =
    timings.some((timing) => timing.wholeSeconds) ||
    (screenInterval && milliseconds > 0 && milliseconds % 1000 === 0);
  return durationLabel(milliseconds, wholeSeconds);
}
