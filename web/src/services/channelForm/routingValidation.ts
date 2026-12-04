import { object, records, text, type Fields } from './model';

export const maxRoutingRules = 32;
export const maxRuleIdLength = 32;
export const maxMatchEntries = 64;
export const defaultMaxTargets = 4;
export const maxAllowedTargets = 8;

export const ruleIdPattern = '[a-z0-9_-]{1,32}';
const ruleIdRegex = new RegExp(`^${ruleIdPattern}$`);
export const ruleIdErrorMessage = 'Use 1 to 32 lowercase letters, digits, _ or -.';
export const duplicateRuleIdErrorMessage = 'Rule ID must be unique in this channel.';
export const maxRoutingRulesErrorMessage = 'Configure at most 32 routing rules.';

export const activityKinds = ['message', 'command', 'interaction', 'event'] as const;
export type ActivityKind = (typeof activityKinds)[number];
const activityKindSet = new Set<string>(activityKinds);
export const activityKindErrorMessage =
  'Choose activity kinds from message, command, interaction, or event.';
export const maxKindsErrorMessage = 'Select at most 64 activity kinds.';

export const consumerIdPattern = '(default|csm_[0-9a-f]{12})';
const consumerIdRegex = new RegExp(`^${consumerIdPattern}$`);
export const consumerIdErrorMessage =
  'Use "default" or "csm_" followed by 12 lowercase hex characters.';
export const unknownTargetErrorMessage = 'Choose a consumer attached to this channel.';
export const pendingTargetErrorMessage =
  'Wait until this consumer finishes setup before routing events to it.';
export const duplicateTargetErrorMessage = 'Each target consumer can only be listed once.';
export const emptyTargetsErrorMessage = 'Select at least 1 target consumer.';
export const maxTargetsOverflowMessage = (max: number) =>
  `Select at most ${max} target ${max === 1 ? 'consumer' : 'consumers'} (channel maximum is ${max}).`;

export interface ConsumerTargetsValidation {
  readonly error?: string;
  readonly itemErrors: readonly (string | undefined)[];
  readonly hasErrors: boolean;
}

export interface ChannelConsumerOption {
  readonly id: string;
  readonly name: string;
  readonly label?: string;
  readonly pending: boolean;
}

export interface InvalidActivityKindEntry {
  readonly index: number;
  readonly value: string;
}

export interface RuleValidation {
  readonly id?: string;
  readonly kinds?: string;
  readonly invalidKinds: readonly InvalidActivityKindEntry[];
  readonly targets?: string;
  readonly targetItems: readonly (string | undefined)[];
}

export interface RoutingRulesValidation {
  readonly rulesError?: string;
  readonly rules: readonly RuleValidation[];
  readonly hasErrors: boolean;
}

export function ruleIdError(value: unknown): string | undefined {
  return typeof value === 'string' && ruleIdRegex.test(value) ? undefined : ruleIdErrorMessage;
}

export function isActivityKind(value: unknown): value is ActivityKind {
  return typeof value === 'string' && activityKindSet.has(value);
}

export function activityKindError(value: unknown): string | undefined {
  return isActivityKind(value) ? undefined : activityKindErrorMessage;
}

export function consumerIdError(value: unknown): string | undefined {
  return typeof value === 'string' && consumerIdRegex.test(value)
    ? undefined
    : consumerIdErrorMessage;
}

export function nextRuleId(rules: readonly Fields[]): string {
  const existing = new Set(rules.map((rule) => text(rule.id)));
  for (let attempt = 0; attempt < 32; attempt++) {
    const candidate = `rule_${crypto.randomUUID().replaceAll('-', '').slice(0, 12)}`;
    if (!existing.has(candidate)) return candidate;
  }
  return `rule_${Date.now().toString(36).slice(-12)}`;
}

export function channelConsumers(routing: Fields): readonly ChannelConsumerOption[] {
  const defaultConsumer = object(routing.default_consumer);
  const options: ChannelConsumerOption[] = [
    {
      id: 'default',
      name: text(defaultConsumer.name, 'default') || 'default',
      label: text(defaultConsumer.label) || undefined,
      pending: false,
    },
  ];
  const seen = new Set<string>(['default']);
  for (const consumer of records(routing.consumers)) {
    const id = text(consumer.id);
    if (!consumerIdRegex.test(id) || seen.has(id)) continue;
    seen.add(id);
    options.push({
      id,
      name: text(consumer.name) || id,
      label: text(consumer.label) || undefined,
      pending: consumer.pending === true,
    });
  }
  return options;
}

export function formatConsumerOption(consumer: ChannelConsumerOption): string {
  const title = consumer.label || consumer.name;
  if (consumer.id === 'default')
    return title && title !== 'default' ? `${title} (default)` : 'default';
  const detail = consumer.pending ? `${consumer.id}, pending` : consumer.id;
  return title && title !== consumer.id ? `${title} (${detail})` : detail;
}

export function effectiveMaxTargets(routing: Fields): number {
  const raw = routing.max_targets;
  if (typeof raw === 'number' && Number.isInteger(raw) && raw >= 1 && raw <= maxAllowedTargets) {
    return raw;
  }
  return raw === undefined ? defaultMaxTargets : maxAllowedTargets;
}

export function validateConsumerTargets(
  rawTargets: unknown,
  routing: Fields,
  { requireReady = false }: { requireReady?: boolean } = {},
): ConsumerTargetsValidation {
  const consumers = channelConsumers(routing);
  const known = new Set(consumers.map((consumer) => consumer.id));
  const pending = new Set(
    consumers.filter((consumer) => consumer.pending).map((consumer) => consumer.id),
  );
  const maxTargets = effectiveMaxTargets(routing);
  const targets = Array.isArray(rawTargets) ? rawTargets : [];
  const error =
    targets.length === 0
      ? emptyTargetsErrorMessage
      : targets.length > maxTargets
        ? maxTargetsOverflowMessage(maxTargets)
        : undefined;

  const seen = new Set<string>();
  const itemErrors = targets.map((item) => {
    const syntaxError = consumerIdError(item);
    if (syntaxError) return syntaxError;
    const targetId = item as string;
    if (!known.has(targetId)) return unknownTargetErrorMessage;
    if (requireReady && pending.has(targetId)) return pendingTargetErrorMessage;
    if (seen.has(targetId)) return duplicateTargetErrorMessage;
    seen.add(targetId);
    return undefined;
  });

  const hasErrors = Boolean(error) || itemErrors.some(Boolean);
  return { error, itemErrors, hasErrors };
}

export function defaultTargetsValidation(routing: Fields): ConsumerTargetsValidation {
  return validateConsumerTargets(routing.default_targets, routing, { requireReady: true });
}

export function routingRulesValidation(routing: Fields): RoutingRulesValidation {
  const rules = records(routing.rules);
  const rulesError = rules.length > maxRoutingRules ? maxRoutingRulesErrorMessage : undefined;

  const idCounts = new Map<string, number>();
  for (const rule of rules) {
    if (typeof rule.id === 'string' && ruleIdRegex.test(rule.id)) {
      idCounts.set(rule.id, (idCounts.get(rule.id) ?? 0) + 1);
    }
  }

  const results: RuleValidation[] = rules.map((rule) => {
    const grammarError = ruleIdError(rule.id);
    const id =
      grammarError ??
      (typeof rule.id === 'string' && (idCounts.get(rule.id) ?? 0) > 1
        ? duplicateRuleIdErrorMessage
        : undefined);

    const when = object(rule.when);
    const rawKinds = Array.isArray(when.kinds) ? when.kinds : [];
    const invalidKinds: InvalidActivityKindEntry[] = [];
    rawKinds.forEach((item, index) => {
      if (!isActivityKind(item)) {
        invalidKinds.push({ index, value: typeof item === 'string' ? item : String(item) });
      }
    });
    const kinds =
      invalidKinds.length > 0
        ? activityKindErrorMessage
        : rawKinds.length > maxMatchEntries
          ? maxKindsErrorMessage
          : undefined;

    const targetValidation = validateConsumerTargets(rule.targets, routing);

    return {
      id,
      kinds,
      invalidKinds,
      targets: targetValidation.error,
      targetItems: targetValidation.itemErrors,
    };
  });

  const hasErrors =
    Boolean(rulesError) ||
    results.some((rule) =>
      Boolean(rule.id || rule.kinds || rule.targets || rule.targetItems.some(Boolean)),
    );

  return { rulesError, rules: results, hasErrors };
}

export function hasInvalidRoutingRules(routing: Fields): boolean {
  return routingRulesValidation(routing).hasErrors;
}

export function hasInvalidRouting(routing: Fields): boolean {
  return defaultTargetsValidation(routing).hasErrors || routingRulesValidation(routing).hasErrors;
}
