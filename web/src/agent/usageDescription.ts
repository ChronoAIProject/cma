import type { AgentUsage } from '../api/types';

const format = new Intl.NumberFormat('en');
const unreported = 'not reported';

export const usageDefinitions = {
  context: 'Latest context usage reported by the model provider.',
  total:
    'Input and output reported across all model calls for this Agent. Each call may include earlier context again.',
  turn: 'Usage from the model calls in this turn.',
  billing: 'Provider-reported input may include cache reads. Billed usage is unavailable here.',
};

export function contextFraction(usage: AgentUsage | undefined): number | undefined {
  const limit = usage?.contextWindow;
  if (usage === undefined || limit === undefined || limit <= 0) return undefined;
  return Math.min(1, Math.max(0, usage.contextUsed / limit));
}

export function reportedCachedInput({
  inputTokens,
  cachedInputTokens,
}: Pick<AgentUsage, 'inputTokens' | 'cachedInputTokens'>) {
  return cachedInputTokens !== undefined &&
    Number.isSafeInteger(cachedInputTokens) &&
    cachedInputTokens >= 0 &&
    cachedInputTokens <= inputTokens
    ? cachedInputTokens
    : undefined;
}

function tokenSplit(
  tokens: Pick<AgentUsage, 'inputTokens' | 'cachedInputTokens' | 'outputTokens'>,
) {
  const { inputTokens, outputTokens } = tokens;
  const cachedInputTokens = reportedCachedInput(tokens);
  const output = `${format.format(outputTokens)} output`;
  if (cachedInputTokens === undefined) {
    return `${format.format(inputTokens)} input · ${output} · Cache split unknown`;
  }
  const uncached = inputTokens - cachedInputTokens;
  return `${format.format(uncached)} uncached input · ${format.format(cachedInputTokens)} cached input · ${output}`;
}

export function usageSummary(usage?: AgentUsage) {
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
    turn: usage.currentTurn && tokenSplit(usage.currentTurn),
  };
}

export function usageDescriptionLines(usage?: AgentUsage): readonly string[] {
  const { context, total, split, turn } = usageSummary(usage);
  return [
    `Context: ${context}. ${usageDefinitions.context}`,
    `Total tokens: ${total}${split === undefined ? '' : ` (${split})`}. ${usageDefinitions.total}`,
    turn === undefined ? '' : `This turn: ${turn}. ${usageDefinitions.turn}`,
    usageDefinitions.billing,
  ].filter(Boolean);
}
