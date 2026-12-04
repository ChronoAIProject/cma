type LimitProblem = {
  readonly status: number;
  readonly code?: string;
  readonly message: string;
  readonly retryAfterMs?: number;
  readonly fundingRetry?: 'same_request' | 'after_funding_change';
};

const modelLimits: Readonly<Record<string, string>> = {
  owner_budget_exhausted: 'The daily model budget for this account has been used.',
  turn_budget_exhausted:
    'This request reached the model budget for one turn. Try a smaller task when budget is available.',
  platform_budget_exhausted:
    'CMA has reached its model budget for this period. Try again once CMA can accept new work.',
  budget_unavailable:
    'CMA cannot check the model budget right now. Try again when budget checks are available.',
  insufficient_credits:
    'The account used for model requests has insufficient credits. Ask the Sandbox owner to check its billing balance before trying again.',
};

export function isModelBudgetRefusal({ status, code }: LimitProblem): boolean {
  return (
    status === 402 &&
    (code === 'owner_budget_exhausted' ||
      code === 'turn_budget_exhausted' ||
      code === 'platform_budget_exhausted' ||
      code === 'budget_unavailable')
  );
}

export function modelLimitMessage(code: string): string | undefined {
  return Object.hasOwn(modelLimits, code) ? modelLimits[code] : undefined;
}

function utcTime(time: Date): string {
  return new Intl.DateTimeFormat(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
    second: '2-digit',
    timeZone: 'UTC',
    hourCycle: 'h23',
    timeZoneName: 'short',
  }).format(time);
}

export function retryDeadline(delay?: number): number | undefined {
  return delay !== undefined && Number.isSafeInteger(delay) && delay > 0 && delay <= 2_147_483_647
    ? Date.now() + delay
    : undefined;
}

function retrySentence(retryAt?: number): string {
  return retryAt === undefined
    ? 'Wait a moment, then try again.'
    : `Try again after ${utcTime(new Date(retryAt))}.`;
}

export function rateLimitMessage(retryAt?: number): string {
  return `Too many requests in a short time. ${retrySentence(retryAt)}`;
}

function dailyReset(message: string): Date | undefined {
  // The owner-budget response currently carries the reset only in its own guidance.
  const match = /The daily window resets at (\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ)\./.exec(message);
  if (!match?.[1]) return undefined;
  const date = new Date(match[1]);
  return Number.isFinite(date.getTime()) && date.toISOString() === match[1].replace('Z', '.000Z')
    ? date
    : undefined;
}

export function limitMessage(
  problem: LimitProblem,
  retryAt = retryDeadline(problem.retryAfterMs),
): string | undefined {
  const { status, code } = problem;
  if (status === 503 && code === 'model_funding_unavailable')
    return problem.fundingRetry === 'same_request' && retryAt !== undefined
      ? `Funding authorization is temporarily unavailable. This submission was refused before work started. ${retrySentence(retryAt)}`
      : 'Funding authorization is temporarily unavailable. Check the status of the original request before trying again.';
  if (status === 402 && code === 'model_funding_insufficient') {
    const guidance =
      'There are not enough model credits for this request. Ask the person who manages model funding to add credits.';
    return problem.fundingRetry === 'after_funding_change'
      ? `${guidance} Then retry the original request.`
      : `${guidance} Check the status of the original request before trying again.`;
  }
  if (status === 429 && code === 'rate_limited') return rateLimitMessage(retryAt);
  if (status === 429 && code === 'sandbox_limit_reached')
    return 'Your Sandbox allowance is full. Review your existing Sandboxes and try again when capacity is available.';
  if (status === 429 && code === 'agent_command_queue_full')
    return `The Agent request queue is full. ${retrySentence(retryAt)}`;
  if (status === 503 && code === 'sandbox_capacity_unavailable')
    return `Sandbox capacity is temporarily full. ${retrySentence(retryAt)}`;
  if (status !== 402 || code === undefined) return undefined;
  const message = modelLimitMessage(code);
  if (code !== 'owner_budget_exhausted') return message;
  const reset = dailyReset(problem.message);
  const recovery =
    reset === undefined
      ? 'Try again after the daily budget resets or more budget is available.'
      : `The budget window resets at ${utcTime(reset)}. Outstanding reservations still count. Try again once budget is available.`;
  return `${message} ${recovery}`;
}
