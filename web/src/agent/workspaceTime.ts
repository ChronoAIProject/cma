export function elapsedTime(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days) return `${days}d ${hours % 24}h`;
  if (hours) return `${hours}h ${minutes % 60}m`;
  return minutes ? `${minutes}m ${seconds % 60}s` : `${seconds}s`;
}

function parseToolTimestamp(value?: string) {
  const match = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d+))?(Z|[+-]\d{2}:\d{2})$/i.exec(
    value ?? '',
  );
  if (!match) return undefined;
  const [, calendar = '', fraction = '', zone = ''] = match;
  const local = calendar.toUpperCase();
  const utcDate = new Date(`${local}Z`);
  // Date normalizes some impossible calendar dates and 24:00 into the next day.
  if (!Number.isFinite(utcDate.getTime()) || utcDate.toISOString() !== `${local}.000Z`)
    return undefined;
  const epochMilliseconds = Date.parse(`${local}${zone.toUpperCase()}`);
  if (!Number.isFinite(epochMilliseconds)) return undefined;
  return { epochSeconds: BigInt(epochMilliseconds / 1000), fraction };
}

export function toolDuration(start?: string, end?: string) {
  const from = parseToolTimestamp(start);
  const to = parseToolTimestamp(end);
  if (!from || !to) return undefined;

  const digits = Math.max(1, from.fraction.length, to.fraction.length);
  const ticksPerSecond = 10n ** BigInt(digits);
  const startTicks = from.epochSeconds * ticksPerSecond + BigInt(from.fraction.padEnd(digits, '0'));
  const finishTicks = to.epochSeconds * ticksPerSecond + BigInt(to.fraction.padEnd(digits, '0'));
  if (finishTicks < startTicks) return undefined;

  return {
    startTicks,
    finishTicks,
    ticks: finishTicks - startTicks,
    ticksPerSecond,
    wholeSeconds: from.fraction.length === 0 || to.fraction.length === 0,
  };
}

export function durationLabel({
  ticks,
  ticksPerSecond,
  wholeSeconds = false,
}: {
  ticks: bigint;
  ticksPerSecond: bigint;
  wholeSeconds?: boolean;
}): string {
  const unit = wholeSeconds ? ticksPerSecond : ticksPerSecond / 10n;
  if (ticks < unit) return wholeSeconds ? '<1s' : '<0.1s';
  const rounded = (ticks + unit / 2n) / unit;
  return wholeSeconds ? `${rounded}s` : `${rounded / 10n}.${rounded % 10n}s`;
}
