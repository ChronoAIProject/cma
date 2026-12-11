import {
  object,
  records,
  text,
  without,
  type EditorSection,
  type Fields,
} from '../../channelForm/model';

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

export const consumerNamePattern = '[a-z][a-z0-9_-]{1,31}';
const consumerNameRegex = new RegExp(`^${consumerNamePattern}$`);
export const consumerNameErrorMessage =
  'Use 2 to 32 characters: start with a lowercase letter, followed by lowercase letters, digits, _ or -.';

export function consumerNameError(value: unknown): string | undefined {
  return typeof value === 'string' && consumerNameRegex.test(value)
    ? undefined
    : consumerNameErrorMessage;
}

export function selectedConsumer(
  routing: Fields,
  section: EditorSection,
): { consumer?: Fields; path?: string } {
  if (section.kind !== 'consumer') return {};
  if (section.id === 'default')
    return { consumer: object(routing.default_consumer), path: '/routing/default_consumer' };
  const consumers = records(routing.consumers);
  const index = consumers.findIndex((v) => v.id === section.id);
  return index >= 0 ? { consumer: consumers[index], path: `/routing/consumers/${index}` } : {};
}

export const routingLimits = {
  max_targets: 8,
  max_hops: 4,
  per_consumer_per_minute: 30,
  per_channel_per_minute: 60,
} as const;

export function routingLimitErrors(value: Fields) {
  const events = object(value.agent_events);
  const invalid = (candidate: unknown, maximum: number) =>
    typeof candidate !== 'number' ||
    !Number.isInteger(candidate) ||
    candidate < 1 ||
    candidate > maximum
      ? `Enter a whole number from 1 to ${maximum}.`
      : undefined;
  return {
    max_targets: invalid(value.max_targets ?? 4, routingLimits.max_targets),
    max_hops: invalid(events.max_hops ?? 2, routingLimits.max_hops),
    per_consumer_per_minute: invalid(
      events.per_consumer_per_minute ?? 10,
      routingLimits.per_consumer_per_minute,
    ),
    per_channel_per_minute: invalid(
      events.per_channel_per_minute ?? 30,
      routingLimits.per_channel_per_minute,
    ),
  };
}

export const initialRouting = (): Fields => ({
  version: 1,
  default_consumer: { name: 'default' },
  consumers: [],
  rules: [],
  default_targets: ['default'],
  max_targets: 4,
  reply_label: 'auto',
});
export function routingRequest(value: Fields): Fields {
  return {
    ...value,
    consumers: records(value.consumers).map((v) =>
      without(v, [
        'profile',
        'profile_digest',
        'provider',
        'agent_key_hash',
        'pending',
        'created_at',
      ]),
    ),
  };
}

export function wildcardError(value: string) {
  if (!value || new TextEncoder().encode(value).length > 512) return 'Enter 1–512 UTF-8 bytes.';
  const star = value.indexOf('*');
  if (star !== -1 && star !== value.length - 1)
    return 'Use a single trailing asterisk for a prefix match, such as qa.order.*.';
}

export function replyLabelError(value: unknown) {
  if (value == null) return;
  if (
    typeof value !== 'string' ||
    [...value].length < 1 ||
    [...value].length > 64 ||
    /[\p{Cc}\p{Bidi_Control}]/u.test(value)
  )
    return 'Use 1–64 characters without control or bidirectional formatting characters.';
}

export function routingIssues(value: Fields, section: EditorSection) {
  const issues: { path: string; message: string }[] = [];
  const add = (path: string, message?: string) => {
    if (message) issues.push({ path: `/routing${path}`, message });
  };
  if (section.kind === 'consumer') {
    const { consumer, path } = selectedConsumer(value, section);
    if (!consumer || !path) return [{ path: '/routing', message: 'Select an attached consumer.' }];
    add(path.slice('/routing'.length) + '/name', consumerNameError(consumer.name));
    add(path.slice('/routing'.length) + '/label', replyLabelError(consumer.label));
    return issues;
  }
  const defaults = defaultTargetsValidation(value);
  add('/default_targets', defaults.error);
  defaults.itemErrors.forEach((message, i) => add(`/default_targets/${i}`, message));
  const rules = routingRulesValidation(value);
  add('/rules', rules.rulesError);
  rules.rules.forEach((rule, i) => {
    const path = `/rules/${i}`;
    add(`${path}/id`, rule.id);
    add(`${path}/when/kinds`, rule.kinds);
    add(`${path}/targets`, rule.targets);
    rule.targetItems.forEach((message, j) => add(`${path}/targets/${j}`, message));
    const when = object(records(value.rules)[i]?.when);
    for (const key of ['event_types', 'event_sources'])
      (Array.isArray(when[key]) ? when[key] : []).forEach((entry: unknown, j: number) =>
        add(`${path}/when/${key}/${j}`, wildcardError(text(entry))),
      );
  });
  for (const [key, message] of Object.entries(routingLimitErrors(value)))
    add(key === 'max_targets' ? '/max_targets' : `/agent_events/${key}`, message);
  return issues;
}

export function telegramReplyUnavailable(sources: unknown) {
  if (!records(sources).some((source) => source.type === 'telegram'))
    return 'Requires a Direct Telegram bot attached to this channel.';
}

export function defaultReplyIssue(routing: Fields, sources: unknown) {
  const reply = object(routing.default_reply);
  if (reply.type === 'telegram_chat')
    return (
      telegramReplyUnavailable(sources) ??
      (reply.source_id === 'telegram' ? undefined : 'Choose the attached Direct Telegram bot.')
    );
  if (
    reply.type === 'relay_conversation' &&
    !records(sources).some(
      (source) =>
        source.type === 'nyxid_relay' && reply.source_id === `relay_${text(source.platform)}`,
    )
  )
    return 'Choose an attached NyxID producer.';
}
