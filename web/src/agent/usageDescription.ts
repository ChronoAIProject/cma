import type { AgentUsage } from '../api/types';

const format = new Intl.NumberFormat('en');
const unreported = 'not reported';

type ContextUsage = Pick<AgentUsage, 'contextUsed' | 'contextWindow'>;
type UsageCounts = Pick<AgentUsage, 'inputTokens' | 'cachedInputTokens' | 'outputTokens'>;

export function contextFraction(usage: ContextUsage | undefined): number | undefined {
  const limit = usage?.contextWindow;
  if (usage === undefined || limit === undefined || limit <= 0) return undefined;
  return Math.min(1, Math.max(0, usage.contextUsed / limit));
}

export function reportedCachedInput({
  inputTokens,
  cachedInputTokens,
}: Pick<UsageCounts, 'inputTokens' | 'cachedInputTokens'>) {
  return cachedInputTokens !== undefined &&
    Number.isSafeInteger(cachedInputTokens) &&
    cachedInputTokens >= 0 &&
    cachedInputTokens <= inputTokens
    ? cachedInputTokens
    : undefined;
}

function tokenSplit(tokens: UsageCounts) {
  const { inputTokens, outputTokens } = tokens;
  const cachedInputTokens = reportedCachedInput(tokens);
  const output = `${format.format(outputTokens)} output`;
  if (cachedInputTokens === undefined) {
    return `${format.format(inputTokens)} input · ${output} · Cache split unknown`;
  }
  const uncached = inputTokens - cachedInputTokens;
  return `${format.format(uncached)} uncached input · ${format.format(cachedInputTokens)} cached input · ${output}`;
}

export function usageSummary(usage?: ContextUsage & UsageCounts) {
  if (usage === undefined) return { context: unreported, total: unreported };

  const fraction = contextFraction(usage);
  const used = format.format(usage.contextUsed);
  const context =
    fraction === undefined || usage.contextWindow === undefined
      ? used
      : `${used} / ${format.format(usage.contextWindow)} (${Math.round(fraction * 100)}%)`;
  return {
    context,
    total: format.format(usage.inputTokens + usage.outputTokens),
    split: tokenSplit(usage),
  };
}
